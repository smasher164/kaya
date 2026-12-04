// kaya's idiomatic surface for JavaScript and TypeScript: the structural
// core plus the tier-1 sugar, bindings/python/kaya/__init__.py's twin in
// plain-JS clothes (docs/js-plan.md §4 records the spellings).
//
// Dispatch runs on the app thread — the worker this module bootstraps
// (runtime.ts) — after the pump pulls from the ring.

import * as runtime from "./runtime.ts";
import * as wire from "./wire.ts";
import { BlobHandle, I64 } from "./wire.ts";

export { wire };

// THE MAIN THREAD IS SURRENDERED HERE, at import: the guest's module body
// runs only in the worker (runtime.ts, surrenderMainThread).
if (runtime.IS_MAIN_THREAD) {
  runtime.surrenderMainThread();
}

// ------------------------------------------------------------- schema

/** The integer field token: an I64 on the wire, a number in JS, exact
 * to ±(2^53 − 1) (crates/kaya/src/spec.rs, MAX_SAFE_INTEGER). */
export const Int: unique symbol = Symbol("kaya.Int");
export type IntToken = typeof Int;
/** A civil date — the value a date picker carries and a `CivilDate` field
 * holds; an I64 in packed decimal on the wire (docs/datetime-plan.md D2). */
export type CivilDate = { readonly year: number; readonly month: number; readonly day: number };
/** A civil time: hour and minute, no seconds (D3). */
export type CivilTime = { readonly hour: number; readonly minute: number };
export const CivilDate: unique symbol = Symbol("kaya.CivilDate");
export const CivilTime: unique symbol = Symbol("kaya.CivilTime");
export type CivilDateToken = typeof CivilDate;
export type CivilTimeToken = typeof CivilTime;
export class TimecodeRate {
  readonly numerator: number;
  readonly denominator: number;
  readonly drop: boolean;
  constructor(numerator: number, denominator = 1, drop = false) {
    for (const value of [numerator, denominator]) {
      if (!Number.isSafeInteger(value)) throw new RangeError(`kaya: timecode rate parts must be safe integers, got ${value}`);
    }
    if (typeof drop !== "boolean") throw new TypeError("kaya: TimecodeRate.drop is a boolean");
    this.numerator = numerator;
    this.denominator = denominator;
    this.drop = drop;
    Object.freeze(this);
  }
}

export type NumberFormat = { readonly kind: "number" } | { readonly kind: "timecode"; readonly rate: TimecodeRate };
export const NumberFormat = Object.freeze({
  number: Object.freeze({ kind: "number" } as const),
  timecode(rate: TimecodeRate): NumberFormat { return Object.freeze({ kind: "timecode", rate: timecodeRate(rate) }); },
});

function timecodeRate(rate: TimecodeRate): TimecodeRate {
  if (rate === null || typeof rate !== "object") {
    throw new TypeError("kaya: timecode rate must have numerator, denominator and drop");
  }
  if (!Number.isSafeInteger(rate.numerator) || !Number.isSafeInteger(rate.denominator)) {
    throw new RangeError("kaya: timecode rate numerator and denominator must be safe integers");
  }
  if (typeof rate.drop !== "boolean") {
    throw new TypeError("kaya: timecode rate drop must be a boolean");
  }
  return rate;
}

function numberFormatWire(format: NumberFormat): string {
  if (format?.kind === "number") return "number";
  if (format?.kind !== "timecode") throw new TypeError("kaya: number format must be number or timecode");
  const r = timecodeRate(format.rate);
  return `timecode:${r.numerator}/${r.denominator}:${r.drop ? "df" : "ndf"}`;
}

/** An sRGB colour, 8 bits a channel, straight alpha: what a colour picker
 * holds and a `kaya.Color` field carries, one packed I64 on the wire
 * (docs/color-picker-plan.md §2). `String(c)` is the scenes' fixed
 * spelling, `336699FF`. */
export class Color {
  readonly r: number;
  readonly g: number;
  readonly b: number;
  readonly a: number;

  constructor(r: number, g: number, b: number, a = 0xff) {
    for (const [name, v] of [["r", r], ["g", g], ["b", b], ["a", a]] as const) {
      if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v > 0xff) {
        throw new TypeError(`kaya: Color.${name} is an integer 0..255, not ${runtime.describe(v)}`);
      }
    }
    this.r = r;
    this.g = g;
    this.b = b;
    this.a = a;
    Object.freeze(this);
  }

  /** `Color.fromHex(0x336699FF)`, the canvas palette's spelling. */
  static fromHex(rgba: number): Color {
    if (typeof rgba !== "number" || !Number.isInteger(rgba) || rgba < 0 || rgba > 0xffffffff) {
      throw new RangeError(`kaya: ${runtime.describe(rgba)} is not a packed colour (0xRRGGBBAA)`);
    }
    return new Color(...wire.unpack_color(rgba));
  }

  hex(): number {
    return wire.pack_color(this.r, this.g, this.b, this.a);
  }

  equals(other: unknown): boolean {
    return other instanceof Color && other.hex() === this.hex();
  }

  toString(): string {
    return this.hex().toString(16).toUpperCase().padStart(8, "0");
  }
}
export type ColorToken = typeof Color;

/** What an image is waiting for (docs/network-images-plan.md N2):
 * LOADING draws the loading look until bytes arrive and keeps an earlier
 * picture while it waits, FAILED the failed look. The class is also the
 * schema token, so a row field of it gives each stamped copy its own. */
export class ImagePhase {
  static readonly SHOWN = new ImagePhase(wire.IMAGE_PHASE_SHOWN, "shown");
  static readonly LOADING = new ImagePhase(wire.IMAGE_PHASE_LOADING, "loading");
  static readonly FAILED = new ImagePhase(wire.IMAGE_PHASE_FAILED, "failed");
  /** @internal */ readonly _wire: number;
  readonly name: string;

  private constructor(wireValue: number, name: string) {
    this._wire = wireValue;
    this.name = name;
    Object.freeze(this);
  }

  /** @internal */
  static _of(wireValue: number): ImagePhase {
    const phase = [ImagePhase.SHOWN, ImagePhase.LOADING, ImagePhase.FAILED].find((p) => p._wire === wireValue);
    if (phase === undefined) throw new RangeError(`kaya: ${wireValue} is no image phase (shown, loading, failed)`);
    return phase;
  }

  toString(): string {
    return this.name;
  }
}
export type ImagePhaseToken = typeof ImagePhase;
/** A stamped copy's document is a FIELD of its row: a Blob carrying the
 * document's own value list (docs/rich-text-plan.md §19). */
export type DocumentToken = typeof Document;
export type Token = StringConstructor | BooleanConstructor | NumberConstructor | Uint8ArrayConstructor | IntToken | CivilDateToken | CivilTimeToken | DocumentToken | ColorToken | PlayerToken | ImagePhaseToken | TintToken | SymbolToken;
export type Schema = { readonly [name: string]: Token };
type FieldOf<T> = T extends TintToken
  ? TintValue
  : T extends SymbolToken
  ? SymbolValue
  : T extends PlayerToken
  ? Player | null
  : T extends ImagePhaseToken
  ? ImagePhase
  : T extends DocumentToken
  ? Document
  : T extends ColorToken
    ? Color
    : T extends StringConstructor
    ? string
    : T extends BooleanConstructor
      ? boolean
      : T extends NumberConstructor
        ? number
        : T extends Uint8ArrayConstructor
          ? Uint8Array
          : T extends IntToken
            ? number
            : T extends CivilDateToken
              ? CivilDate
              : T extends CivilTimeToken
                ? CivilTime
                : never;
/** A record's fields as a plain object — what `insert` takes and the
 * mirror holds. */
export type Fields<S extends Schema> = { -readonly [K in keyof S]: FieldOf<S[K]> };
/** The row tracer inside a For over a record collection: one FieldRef
 * per schema field, ready to bind. */
export type Row<S extends Schema> = { readonly [K in keyof S]: FieldRef };

/** A record type: callable and constructible from its fields, and the
 * schema itself (the wire-typed fields in declaration order). */
export interface RecordType<S extends Schema = Schema> {
  (fields: Fields<S>): Fields<S>;
  new (fields: Fields<S>): Fields<S>;
  readonly schema: S;
  readonly name: string;
  readonly prototype: Fields<S>;
}

function wireTag(token: Token, name: string): number {
  if (token === String) return wire.VALUE_STR;
  if (token === Boolean) return wire.VALUE_BOOL;
  if (token === Number) return wire.VALUE_F64;
  if (token === Uint8Array) return wire.VALUE_BLOB;
  if (token === Int) return wire.VALUE_I64;
  if (token === CivilDate || token === CivilTime || token === ImagePhase || token === Color || token === Player || token === Tint || token === Symbol_) return wire.VALUE_I64;
  if (token === Document) return wire.VALUE_BLOB;
  throw new TypeError(
    `kaya: field ${JSON.stringify(name)} has no wire type — a schema names String, Boolean, Number, kaya.Int, kaya.CivilDate, kaya.CivilTime, kaya.Color, kaya.Player, kaya.ImagePhase, kaya.Document or Uint8Array per field`,
  );
}

/** A Document's wire bytes: ONE flat value list — {u32 count, u32
 * reserved}, then per value {u32 tag, u32 len, payload, padded to 8} —
 * laid out as crates/kaya/src/spec.rs' DOCUMENT_FIELD: the extra, the text,
 * then four values per run. */
function documentBytes(doc: Document): Uint8Array {
  const out: number[] = [];
  const u32 = (v: number): void => {
    out.push(v & 0xff, (v >>> 8) & 0xff, (v >>> 16) & 0xff, (v >>> 24) & 0xff);
  };
  const pad = (): void => {
    while (out.length % 8 !== 0) out.push(0);
  };
  const str = (v: string): void => {
    const utf8 = Buffer.from(v, "utf8");
    u32(wire.VALUE_STR);
    u32(utf8.length);
    for (const byte of utf8) out.push(byte);
    pad();
  };
  const i64 = (v: number): void => {
    u32(wire.VALUE_I64);
    u32(8);
    const big = BigInt(v);
    for (let at = 0n; at < 8n; at++) out.push(Number((big >> (at * 8n)) & 0xffn));
  };
  u32(2 + doc.runs.length * 4);
  u32(0);
  str(doc.extra);
  str(doc.text);
  for (const mark of doc.runs) {
    i64(mark.range[0]);
    i64(mark.range[1]);
    str(mark.name);
    str(mark.value);
  }
  return Uint8Array.from(out);
}

/** `documentBytes`' inverse, for a row an undo restored: the delta carries
 * a Document field as a blob and the decoder redeems it to these bytes
 * (crates/kaya/src/wire.rs, `read_document_blob`). */
function documentOfBytes(bytes: Uint8Array): Document {
  if (!(bytes instanceof Uint8Array)) {
    throw new TypeError(`kaya: a restored Document field carries bytes, not ${runtime.describe(bytes)}`);
  }
  const count = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(0, true);
  const values: wire.Decoded[] = [];
  let at = 8;
  for (let i = 0; i < count; i++) {
    let value: wire.Decoded;
    [value, at] = wire.parse_value(bytes, at);
    values.push(value);
  }
  const [extra, text] = values;
  if (typeof extra !== "string" || typeof text !== "string") {
    throw new Error(`kaya: a document blob starts with its extra and its text (spec.rs DOCUMENT_FIELD); this one holds ${values.length} value(s)`);
  }
  const doc = new Document(text, [], extra);
  for (let i = 2; i + 3 < values.length; i += 4) {
    doc.runs.push(makeRun([values[i] as number, values[i + 1] as number], values[i + 2] as string, values[i + 3] as string));
  }
  return doc;
}

/** A civil date's components, refused BY NAME when they are not one — a
 * plain object cannot type this the way DateOnly or LocalDate does, so
 * the packing site is the wall (docs/datetime-plan.md D2). */
export function dateParts(what: string, v: unknown): [number, number, number] {
  const d = v as CivilDate;
  if (typeof v !== "object" || v === null || typeof d.year !== "number" || typeof d.month !== "number" || typeof d.day !== "number") {
    throw new TypeError(`kaya: ${what} is a civil date {year, month, day}, not ${runtime.describe(v)}`);
  }
  const { year, month, day } = d;
  if (!Number.isInteger(year) || !Number.isInteger(month) || !Number.isInteger(day)) {
    throw new TypeError(`kaya: ${what} takes whole year, month and day, not ${year}-${month}-${day}`);
  }
  if (month < 1 || month > 12) throw new TypeError(`kaya: ${what} has month ${month}, which is not a month (1..12)`);
  if (day < 1 || day > daysInMonth(year, month)) {
    throw new TypeError(`kaya: ${what} has day ${day}, which ${year}-${String(month).padStart(2, "0")} does not have`);
  }
  return [year, month, day];
}

function daysInMonth(year: number, month: number): number {
  const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
  return [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1]!;
}

/** A civil time's hour and minute, refused by name when they are not one. */
export function timeParts(what: string, v: unknown): [number, number] {
  const t = v as CivilTime;
  if (typeof v !== "object" || v === null || typeof t.hour !== "number" || typeof t.minute !== "number") {
    throw new TypeError(`kaya: ${what} is a civil time {hour, minute}, not ${runtime.describe(v)}`);
  }
  const { hour, minute } = t;
  if (!Number.isInteger(hour) || !Number.isInteger(minute)) {
    throw new TypeError(`kaya: ${what} takes a whole hour and minute, not ${hour}:${minute}`);
  }
  if (hour < 0 || hour > 23) throw new TypeError(`kaya: ${what} has hour ${hour}, which is not an hour (0..23)`);
  if (minute < 0 || minute > 59) throw new TypeError(`kaya: ${what} has minute ${minute}, which is not a minute (0..59)`);
  return [hour, minute];
}

function civilDate(packed: number): CivilDate {
  const [year, month, day] = wire.unpack_date(packed);
  return { year, month, day };
}

function civilTime(packed: number): CivilTime {
  const [hour, minute] = wire.unpack_time(packed);
  return { hour, minute };
}

/** Declare a record type: the schema IS the type, and the result both
 * calls and constructs — `Todo({title, done})`, `new Todo({...})`,
 * `entry instanceof Todo` in a sum's handlers. */
export function record<S extends Schema>(schema: S, name = "Record"): RecordType<S> {
  for (const field of Object.keys(schema)) wireTag(schema[field]!, field);
  if (Object.keys(schema).length === 0) throw new TypeError(`kaya: ${name} has no wire-typed fields`);
  const ctor = function (this: unknown, fields: Fields<S>): Fields<S> {
    const out = Object.create(ctor.prototype) as Fields<S>;
    Object.assign(out, fields);
    return out;
  } as unknown as RecordType<S>;
  Object.defineProperty(ctor, "schema", { value: schema, enumerable: true });
  Object.defineProperty(ctor, "name", { value: name });
  return ctor;
}

// ---------------------------------------------------------------- state

let _app: App | null = null;
let _tx: Uint8Array[] | null = null;
const _parents: (number | null)[] = []; // the container stack; null marks a template body's floor
const _menuScopes: MenuScope[] = [];
const _forStack: number[] = [];
const _openTraces: ForTrace[] = [];
const _forCollections: Collection<unknown, unknown>[] = [];
let _tplDepth = 0; // 0 = live zone; >0 = declaring a blueprint
const _canvasViewboxes = new Map<number, [number, number]>();
let _pendingRoot: Handle | null = null;

function pendingRoot(): Handle | null {
  return _pendingRoot;
}
let _recording = false;
let _journal: Map<unknown, () => void> | null = null;
let _implicit = false; // the open _tx was opened by a mutation, not a scope

/** The JS spelling of the rule the other bindings get from types: a
 * transaction belongs to the app thread. Every worker gets its OWN copy
 * of this module, so a foreign thread has no `_tx` to stamp into — what
 * it has is no App at all, and this names the way out. */
function requireAppThread(): void {
  if (runtime.CAPTURE_WORKER_OF !== null) {
    throw new Error(
      `kaya: a transaction belongs to the app thread — this is capture ${runtime.CAPTURE_WORKER_OF}'s worker, ` +
        "which holds none. To touch the scene, kaya.postToApp(message) here and answer it in the " +
        "capture's onMessage, which runs as a transaction on the app thread.",
    );
  }
  if (!runtime.IS_APP_THREAD || _app === null) {
    throw new Error(
      "kaya: a transaction belongs to the app thread — this thread is not the one kaya's " +
        "App was created on. To mutate from elsewhere use app.post(fn) on the app thread, " +
        "which runs fn as a transaction over there (a worker reaches it through postMessage).",
    );
  }
}

function records(): Uint8Array[] {
  if (_tx === null) openImplicit();
  return _tx!;
}

// This transaction's plain text writes, so a widget made rich after its text
// seeds its mirror with that text, as the core's does.
let _plain: [Uint8Array[] | null, Map<number, string>] = [null, new Map()];

function notePlainText(widget: number, text: string): void {
  if (_plain[0] !== _tx) _plain = [_tx, new Map()];
  _plain[1].set(widget, text);
}

function plainText(widget: number): string {
  return _plain[0] === _tx ? (_plain[1].get(widget) ?? "") : "";
}

/** THE IMPLICIT TRANSACTION (docs/js-plan.md §4): a mutation with no
 * transaction open opens one and a microtask commits it — one
 * continuation, one atomic batch. Declarations never open one, and a
 * top-level scope opened while one is pending commits it first. THE
 * RESIDUE: nothing sees a continuation throw, so writes before the throw
 * stand. */
function openImplicit(): void {
  requireAppThread();
  _tx = [];
  _journal = new Map();
  _implicit = true;
  queueMicrotask(commitImplicit);
}

function commitImplicit(): void {
  if (_tx === null || !_implicit) return;
  const recs = _tx;
  _tx = null;
  _journal = null;
  _implicit = false;
  ship(recs);
}

/** Submit one transaction, the pending link-route declarations ahead of
 * it, in declaration order (docs/app-links-plan.md §4; Rust's
 * PENDING_ROUTES drained head-first by Tx::commit is the shape). */
function ship(recs: Uint8Array[]): void {
  const pending = app()._pendingRecords;
  const all = pending.length > 0 ? [...pending.splice(0), ...recs] : recs;
  if (all.length > 0) runtime.submit(all);
}

function journalOnce(key: unknown, restore: () => void): void {
  if (_journal !== null && !_journal.has(key)) _journal.set(key, restore);
}

/** journalOnce for the one restore whose SNAPSHOT costs O(model): taken
 * once per transaction, never per mutation (docs/deferred.md, "the
 * Python binding's insert is quadratic"). */
function journalInstances(coll: Collection<unknown, unknown>): void {
  if (_journal === null || _journal.has(coll)) return;
  const old = new Map<string, Map<unknown, unknown>>();
  for (const [path, entries] of coll._instances) old.set(path, new Map(entries));
  _journal.set(coll, () => {
    coll._instances.clear();
    for (const [path, entries] of old) coll._instances.set(path, entries);
  });
}

function guardTracerEscape(): void {
  if (!(_recording || _tplDepth > 0)) {
    throw new Error(
      "kaya: element tracers exist at record time only — a handler receives the stamped " +
        "copy's keys and reads the model (get()/items()), never the tracer",
    );
  }
}

function autoParent(childId: number): void {
  const top = _parents[_parents.length - 1];
  if (_parents.length > 0 && top !== null && top !== undefined) {
    records().push(wire.tx_add_child(top, childId));
  }
}

function guardMirrorRead(what: string): void {
  if (_recording || _tplDepth > 0) {
    throw new Error(
      `kaya: ${what} reads a mirror snapshot, which would freeze this branch at record time — ` +
        "bind the signal (or use kaya.when / kaya.forEach) in templates; read mirrors in handlers",
    );
  }
}

function textValue(what: string, text: unknown): string {
  if (typeof text !== "string") {
    throw new TypeError(
      `kaya: ${what} takes a string, not ${runtime.describe(text)} — encoded image bytes belong on kaya.image(bytes)`,
    );
  }
  return text;
}

/** A mark/format attribute's value: a JS boolean for a flag attribute
 * ("italic", "starred", ...), coerced to the wire's own "true"/"false"
 * spelling; a string passes through for an attribute that genuinely
 * carries one ("link", "block"). */
function markValue(what: string, value: unknown): string {
  if (typeof value === "boolean") return String(value);
  return textValue(what, value);
}

/** One text range, normalized to the [start, stop] pair the wire
 * carries: UTF-8 BYTE offsets, non-negative, integers. Everything else
 * malformed is the core's to refuse with the text in hand. */
function textRange(what: string, span: unknown): [number, number] {
  if (!Array.isArray(span) || span.length !== 2) {
    throw new TypeError(
      `kaya: ${what} takes a text range — a [start, stop] pair of UTF-8 byte offsets — not ${runtime.describe(span)}`,
    );
  }
  const [start, stop] = span as [unknown, unknown];
  for (const [name, offset] of [
    ["start", start],
    ["stop", stop],
  ] as const) {
    if (typeof offset !== "number" || !Number.isInteger(offset)) {
      throw new TypeError(`kaya: ${what}: a range's ${name} is a UTF-8 byte offset (integer), not ${runtime.describe(offset)}`);
    }
    if (offset < 0) {
      throw new RangeError(
        `kaya: ${what}: a range's ${name} is ${offset} — offsets count from the start of the text and kaya has no end-relative spelling (indexOf answers -1 for no match; test for it)`,
      );
    }
  }
  if ((start as number) > (stop as number)) {
    throw new RangeError(`kaya: ${what}: a range runs ${start}..${stop}, a reversed span`);
  }
  return [start as number, stop as number];
}

/** A span the CORE sent, refused by name if its ends are out of order.
 * No scene reaches it — the core always sends ordered spans. */
function decodedSpan(what: string, start: unknown, stop: unknown): Span {
  if ((start as number) > (stop as number)) {
    throw new Error(`kaya: a ${what} carries ${start}..${stop}, a reversed span`);
  }
  return [start as number, stop as number];
}

/** A key on the wire: an integer number rides as an I64, anything else
 * as itself (docs/js-plan.md §4). */
function keyValue(key: unknown): wire.WireValue {
  if (typeof key === "number" && Number.isInteger(key)) return new I64(key);
  if (typeof key === "number" || typeof key === "string" || typeof key === "boolean") return key;
  throw new TypeError(`kaya: a key is a string or a number, not ${runtime.describe(key)}`);
}

function keyPath(path: readonly unknown[]): wire.WireValue[] {
  return path.map(keyValue);
}

/** A signal's value on the wire: a number is an F64 — no prop takes an
 * I64, and every integer derivation is computed here (docs/js-plan.md §4). */
function signalValue(what: string, v: unknown): wire.WireValue {
  if (typeof v === "number" || typeof v === "string" || typeof v === "boolean") return v;
  if (v instanceof Color) return new wire.I64(v.hex());
  if (v instanceof ImagePhase) return new wire.I64(v._wire);
  // A live image's source; handles are single-submit, so every write
  // registers its own (docs/network-images-plan.md N6).
  if (v instanceof Uint8Array) return new BlobHandle(runtime.registerBlob(v));
  if (typeof v === "object" && v !== null && "year" in v) return new wire.I64(wire.pack_date(...dateParts(what, v)));
  if (typeof v === "object" && v !== null && "hour" in v) return new wire.I64(wire.pack_time(...timeParts(what, v)));
  throw new TypeError(`kaya: ${what} takes a string, a number, a boolean, a civil date, a civil time, a kaya.Color, a kaya.ImagePhase or bytes, not ${runtime.describe(v)}`);
}

/** A co-located handler. The parameters are open because the arity
 * varies by zone: a template copy's keys come FIRST, then the payload —
 * onToggle(checked) live, onToggle(key, checked) in a row. */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type Handler = (...args: any[]) => void;

// -------------------------------------------------------------- signals

export class Signal<T = unknown> {
  readonly id: number;
  /** @internal */ _mirror: T;
  /** @internal */ _dependents: Derived<unknown, unknown>[] = [];

  /** @internal */
  constructor(id: number, initial: T) {
    this.id = id;
    this._mirror = initial;
  }

  set(value: T): void {
    const old = this._mirror;
    journalOnce(this, () => {
      this._mirror = old;
    });
    records().push(wire.tx_write_signal(this.id, signalValue("a signal write", value)));
    this._mirror = value;
    for (const derived of this._dependents) derived._recompute();
  }

  // No read method, deliberately: signals are a render pipe, not a
  // state bus. The internal mirror feeds derivations and skips no-op
  // derived writes.

  /** @internal */
  _derive<U>(compute: (v: T) => U): Signal<U> {
    const derived = new Derived<T, U>(app()._next("signal"), this, compute);
    app()._signals.set(derived.id, derived as Signal<unknown>);
    records().push(wire.tx_create_signal(derived.id, signalValue("a derived signal", derived._mirror)));
    this._dependents.push(derived as Derived<unknown, unknown>);
    return derived;
  }

  /** A derived boolean signal: this value === other. */
  eq(other: T): Signal<boolean> {
    return this._derive((v) => v === other);
  }
  ne(other: T): Signal<boolean> {
    return this._derive((v) => v !== other);
  }
  lt(other: T): Signal<boolean> {
    return this._derive((v) => (v as number) < (other as number));
  }
  gt(other: T): Signal<boolean> {
    return this._derive((v) => (v as number) > (other as number));
  }
  le(other: T): Signal<boolean> {
    return this._derive((v) => (v as number) <= (other as number));
  }
  ge(other: T): Signal<boolean> {
    return this._derive((v) => (v as number) >= (other as number));
  }
  /** A derived string signal: `count.fmt((n) => `${n} items`)`. */
  fmt(format: (v: T) => string): Signal<string> {
    return this._derive(format);
  }
}

/** Binding-maintained: recomputed when the source is written, the write
 * batched into the same transaction. The core sees an ordinary signal. */
class Derived<T, U> extends Signal<U> {
  private readonly _source: Signal<T>;
  private readonly _compute: (v: T) => U;

  constructor(id: number, source: Signal<T>, compute: (v: T) => U) {
    super(id, compute(source._mirror));
    this._source = source;
    this._compute = compute;
  }

  override set(_value: U): void {
    throw new Error("kaya: derived signals are written by their source");
  }

  /** @internal */
  _recompute(): void {
    const next = this._compute(this._source._mirror);
    if (next !== this._mirror) {
      const old = this._mirror;
      journalOnce(this, () => {
        this._mirror = old;
      });
      records().push(wire.tx_write_signal(this.id, signalValue("a derived signal", next)));
      this._mirror = next;
      for (const derived of this._dependents) derived._recompute();
    }
  }
}

/** A derived string over ANY number of signals, from a template literal:
 * kaya.fmt`${count} items left` (docs/js-plan.md §4). A signal
 * interpolates as its current value and the string is recomputed
 * binding-side whenever any of them moves. */
function fmtTemplate(strings: TemplateStringsArray, ...parts: readonly unknown[]): Signal<string> {
  if (!Array.isArray(strings) || !("raw" in strings)) {
    throw new TypeError("kaya: fmt is a template tag — kaya.fmt`${signal} text`; Signal.fmt((v) => ...) is the function form");
  }
  const sources: Signal<unknown>[] = [];
  for (const part of parts) {
    if (part instanceof Signal) sources.push(part);
    else if (part instanceof Element || part instanceof FieldRef || part instanceof CaseElement) {
      throw new TypeError("kaya: fmt interpolates signals and constants; a row's field is bound with { bind: field }, not formatted");
    }
  }
  const compute = (): string => {
    let out = strings[0] ?? "";
    parts.forEach((part, i) => {
      out += String(part instanceof Signal ? part._mirror : part) + (strings[i + 1] ?? "");
    });
    return out;
  };
  const derived = new TemplateDerived(app()._next("signal"), sources, compute);
  app()._signals.set(derived.id, derived as Signal<unknown>);
  records().push(wire.tx_create_signal(derived.id, signalValue("a formatted signal", derived._mirror)));
  for (const source of sources) source._dependents.push(derived as unknown as Derived<unknown, unknown>);
  return derived;
}

class TemplateDerived extends Signal<string> {
  private readonly _compute: () => string;

  constructor(id: number, _sources: readonly Signal<unknown>[], compute: () => string) {
    super(id, compute());
    this._compute = compute;
  }

  override set(_value: string): void {
    throw new Error("kaya: a formatted signal is written by the signals it interpolates");
  }

  _recompute(): void {
    const next = this._compute();
    if (next !== this._mirror) {
      const old = this._mirror;
      journalOnce(this, () => {
        this._mirror = old;
      });
      records().push(wire.tx_write_signal(this.id, signalValue("a formatted signal", next)));
      this._mirror = next;
      for (const derived of this._dependents) derived._recompute();
    }
  }
}

class CollectionDerived<E, U> extends Signal<U> {
  private readonly _coll: BoundCollection<E, unknown>;
  private readonly _compute: (entries: Map<Key, E>) => U;

  constructor(id: number, coll: BoundCollection<E, unknown>, compute: (entries: Map<Key, E>) => U) {
    super(id, compute(new Map(coll._mirror())));
    this._coll = coll;
    this._compute = compute;
  }

  override set(_value: U): void {
    throw new Error("kaya: derived signals are written by their source");
  }

  /** @internal */
  _recompute(): void {
    const next = this._compute(new Map(this._coll._mirror()));
    if (next !== this._mirror) {
      const old = this._mirror;
      journalOnce(this, () => {
        this._mirror = old;
      });
      records().push(wire.tx_write_signal(this.id, signalValue("a derived signal", next)));
      this._mirror = next;
      for (const derived of this._dependents) derived._recompute();
    }
  }
}

/** A bindable source for a text prop: a constant, a Signal, the enclosing
 * For's element, or one of its fields. */
export type Bindable = Signal<unknown> | Element | FieldRef;

/** One prop write from whichever source the guest handed over. The
 * source arms come first and the constant arm last (Python's ordering,
 * for its reason: the constant arm coerces). */
function propSource(
  what: string,
  handle: Handle,
  value: unknown,
  constFn: (id: number, v: string) => Uint8Array,
  signalFn: (id: number, sig: number) => Uint8Array,
  elementFn: (id: number, level: number, field?: number) => Uint8Array,
): Uint8Array {
  if (value instanceof Signal) return signalFn(handle.id, value.id);
  if (value instanceof FieldRef) return elementFn(handle.id, value._level(), value._index);
  if (value instanceof Element) return elementFn(handle.id, value._level());
  if (value instanceof CaseElement) {
    throw new TypeError(
      `kaya: ${what} takes a string, a Signal or one of the row's fields (row.title), not a case element — inside a case arm project the field: .a11yLabel(note.text)`,
    );
  }
  return constFn(handle.id, textValue(what, value));
}

// -------------------------------------------------------------- handles

/** What carries props: a live widget, or a template node. One handle
 * type serves both zones because the transaction is ambient; which
 * sources are reachable differs by zone, not the call. */
export class Handle {
  numberFormat(format: NumberFormat): this {
    records().push(wire.tx_set_format(this.id, numberFormatWire(format)));
    return this;
  }

  readonly id: number;

  /** @internal */
  constructor(id: number) {
    this.id = id;
  }

  /** The accessibility IDENTIFIER: a stable authored key automation
   * addresses it by, never spoken. In a template take it from the row
   * (`row.slug`): the copies of one node share a node id. Chains. */
  a11yId(ident: Bindable | string): this {
    records().push(propSource("a11yId", this, ident, wire.tx_set_a11y_id, wire.tx_bind_a11y_id, wire.tx_bind_a11y_id_element));
    return this;
  }

  /** What ACTIVATING this widget does, as a verb phrase. Activation
   * kinds only; the root rejects it elsewhere. Chains. */
  a11yHint(hint: Bindable | string): this {
    records().push(propSource("a11yHint", this, hint, wire.tx_set_a11y_hint, wire.tx_bind_a11y_hint, wire.tx_bind_a11y_hint_element));
    return this;
  }

  /** The accessibility LABEL: what an assistive client speaks. The row's
   * own field is the case this exists for. Chains. */
  a11yLabel(label: Bindable | string): this {
    records().push(propSource("a11yLabel", this, label, wire.tx_set_a11y_label, wire.tx_bind_a11y_label, wire.tx_bind_a11y_label_element));
    return this;
  }

  /** HELP TEXT: one short sentence saying what this control is or does.
   * The platform picks the surface — a tooltip on the desktops, nothing
   * visible on the iPhone — and hands it to the assistive reader
   * (docs/tooltip-plan.md T1/T2). An authored `a11yHint` wins the hint
   * slot. Chains. */
  help(text: Bindable | string): this {
    records().push(propSource("help", this, text, wire.tx_set_help, wire.tx_bind_help, wire.tx_bind_help_element));
    return this;
  }

  /** The PROMPT this field shows while its text is empty
   * (docs/search-plan.md S3): the platform's own placeholder, never part
   * of the text and never emitted. Entry, textarea and search only,
   * checked at the root. Chains. */
  placeholder(text: Bindable | string): this {
    records().push(propSource("placeholder", this, text, wire.tx_set_placeholder, wire.tx_bind_placeholder, wire.tx_bind_placeholder_element));
    return this;
  }

  /** This label, entry or textarea in the platform's own monospaced face,
   * the family and never the size (docs/code-surface-plan.md M1). Chains. */
  monospaced(on = true): this {
    if (typeof on !== "boolean") throw new TypeError(`kaya: monospaced takes a boolean, got ${typeof on}`);
    records().push(wire.tx_set_monospaced(this.id, on));
    return this;
  }

  /** This label, entry or textarea in an INSTALLED family by name, the
   * user's pick from `kaya.onFontFamilies`; a family the platform does not
   * have falls back to the role. Empty unsets it
   * (docs/code-surface-plan.md M2). Chains. */
  family(name: Bindable | string): this {
    records().push(propSource("family", this, name, wire.tx_set_family, wire.tx_bind_family, wire.tx_bind_family_element));
    return this;
  }

  /** This label, entry or textarea at that multiple of the size the
   * platform gives it, 0.5 to 3 (docs/code-surface-plan.md S1). Chains. */
  textScale(scale: number): this {
    if (typeof scale !== "number") throw new TypeError(`kaya: textScale takes a number, got ${typeof scale}`);
    records().push(wire.tx_set_text_scale(this.id, scale));
    return this;
  }

  /** This label, entry or textarea at a face weight, the OpenType class 1
   * to 1000; a weight the family lacks is matched and a missing bold
   * synthesized (docs/font-picker-plan.md §2.3). Chains. */
  fontWeight(weight: number): this {
    if (!Number.isInteger(weight)) throw new TypeError(`kaya: fontWeight takes a whole number, got ${weight}`);
    records().push(wire.tx_set_font_weight(this.id, weight));
    return this;
  }

  /** This label, entry or textarea slanted, synthesized where the family
   * has no slanted face. Chains. */
  fontItalic(on = true): this {
    if (typeof on !== "boolean") throw new TypeError(`kaya: fontItalic takes a boolean, got ${typeof on}`);
    records().push(wire.tx_set_font_italic(this.id, on));
    return this;
  }

  /** This label, entry or textarea at a face width, 1 to 9 (5 normal). Chains. */
  fontWidth(width: number): this {
    if (!Number.isInteger(width)) throw new TypeError(`kaya: fontWidth takes a whole number, got ${width}`);
    records().push(wire.tx_set_font_width(this.id, width));
    return this;
  }

  /** What this entry or secure field holds, so the platform's password
   * manager, one-time-code autofill and keyboard can act on it
   * (docs/autofill-plan.md A1-A3); "none" takes the hint away. Chains. */
  contentType(content: ContentType): this {
    records().push(wire.tx_set_content_type(this.id, contentTypeValue(content)));
    return this;
  }

  /** Whether this secure field shows its text (docs/reveal-plan.md V1): a
   * constant, a Signal, or the row's own field. The write never echoes as
   * a toggle. Chains. */
  revealed(on: boolean | Signal<boolean> | FieldRef = true): this {
    if (on instanceof Signal) records().push(wire.tx_bind_revealed(this.id, on.id));
    else if (on instanceof FieldRef) records().push(wire.tx_bind_revealed_element(this.id, on._level(), on._index));
    else if (typeof on === "boolean") records().push(wire.tx_set_revealed(this.id, on));
    else throw new Error(`kaya: revealed takes a boolean, a Signal or one of the row's fields, got ${typeof on}`);
    return this;
  }

  /** Takes this widget off the screen and out of the layout, its state
   * kept: `when` controls existence, `hidden` controls space (DESIGN.md,
   * Structural operators). A constant, a Signal, or the row's own field,
   * so each stamped copy hides on its own. Chains. */
  hidden(on: boolean | Signal<boolean> | FieldRef = true): this {
    if (on instanceof Signal) records().push(wire.tx_bind_hidden(this.id, on.id));
    else if (on instanceof FieldRef) records().push(wire.tx_bind_hidden_element(this.id, on._level(), on._index));
    else if (typeof on === "boolean") records().push(wire.tx_set_hidden(this.id, on));
    else throw new Error(`kaya: hidden takes a boolean, a Signal or one of the row's fields, got ${typeof on}`);
    return this;
  }

  /** An expander's second header line (docs/expander-plan.md K3): a
   * constant, a Signal, or the row's own field; empty draws none. Chains. */
  summary(text: Bindable | string): this {
    records().push(propSource("summary", this, text, wire.tx_set_summary, wire.tx_bind_summary, wire.tx_bind_summary_element));
    return this;
  }

  /** Whether an expander's body shows (docs/expander-plan.md K4): a
   * constant, a Signal, or the row's own field, which a stamped copy
   * requires (K10). The write never echoes as a toggle. Chains. */
  expanded(on: boolean | Signal<boolean> | FieldRef = true): this {
    if (on instanceof Signal) records().push(wire.tx_bind_expanded(this.id, on.id));
    else if (on instanceof FieldRef) records().push(wire.tx_bind_expanded_element(this.id, on._level(), on._index));
    else if (typeof on === "boolean") records().push(wire.tx_set_expanded(this.id, on));
    else throw new Error(`kaya: expanded takes a boolean, a Signal or one of the row's fields, got ${typeof on}`);
    return this;
  }

  /** Gives this secure field its own show/hide toggle; each flip reaches
   * the field's onToggle (docs/reveal-plan.md V1, V2). Chains. */
  revealable(): this {
    records().push(wire.tx_set_revealable(this.id, true));
    return this;
  }

  /** The DESTINATION a `role("link")` label opens
   * (docs/tasks-s2-plan.md T3): the platform's own opener takes it and
   * nothing is emitted. Chains. */
  href(url: Bindable | string): this {
    records().push(propSource("href", this, url, wire.tx_set_href, wire.tx_bind_href, wire.tx_bind_href_element));
    return this;
  }

  /** Whether this widget spans its container's cross axis — a column's
   * width, a row's height — whatever the container's `align`
   * (docs/layout-knobs-plan.md §1). Unset, the kind's own default holds.
   * Chains. */
  fill(on: boolean): this {
    records().push(wire.tx_set_fill(this.id, Boolean(on)));
    return this;
  }

  /** Where this overlay sits in its layers container's box
   * (docs/layering-plan.md LY3). Chains. */
  place(place: PlaceValue | PlaceName): this {
    records().push(wire.tx_set_place(this.id, placeValue(place)));
    return this;
  }

  /** This textarea carries ATTRIBUTE RUNS (docs/rich-text-plan.md R1):
   * setDocument, applyEdit, format, and the onEdit/onFormat deltas. Off,
   * none of that exists and the widget is the plain uncontrolled field.
   * Chains. */
  rich(on = true): this {
    if (this instanceof Widget && !this.isNode) app()._mirrorRich(this.id, Boolean(on));
    records().push(wire.tx_set_rich(this.id, Boolean(on)));
    return this;
  }

  /** This textarea SUBMITS on Return (docs/submit-plan.md S2): Return
   * publishes `onSubmit` and Shift+Return inserts the newline; the phone
   * keyboard's key says Send. Off, Return is a newline. Chains. */
  submits(on = true): this {
    records().push(wire.tx_set_submits(this.id, Boolean(on)));
    return this;
  }

  /** The app owns this rich textarea's undo (docs/rich-text-plan.md R6,
   * §14): the native stack is off, and Edit>Undo/Redo reach the app
   * through the role item's own `onActivate` while canUndo/canRedo say
   * whether they are enabled. Chains. */
  ownUndo(on = true): this {
    records().push(wire.tx_set_own_undo(this.id, Boolean(on)));
    return this;
  }

  /** THE GRID THAT FITS (docs/layout-knobs-plan.md §3): as many columns
   * as fit this grid's width at `minWidth` DIP each, sharing the extra.
   * An explicit `columnsWhen` still wins while its class holds. Chains. */
  columnsAuto(minWidth: number): this {
    records().push(wire.tx_set_columns(this.id, 0));
    records().push(wire.tx_set_min_column_width(this.id, Number(minWidth)));
    return this;
  }

  /** A ROW THAT FLOWS (docs/layout-knobs-plan.md §2): children keep their
   * natural size and move onto the next line when the row runs out of
   * width, leading-aligned, the row's `spacing` on both axes. No child of
   * a wrapping row may grow. Chains. */
  wrap(on: boolean): this {
    records().push(wire.tx_set_wrap(this.id, Boolean(on)));
    return this;
  }

  /** Declare what this widget takes from a paste — the closed kinds by
   * name plus any custom format ids. Constant in a template: an accept
   * list describes the prototype, not the row. Chains. */
  accepts(...kinds: string[]): this {
    for (const kind of kinds as readonly unknown[]) {
      if (kind instanceof Signal || kind instanceof Element || kind instanceof CaseElement || kind instanceof FieldRef) {
        throw new TypeError(
          `kaya: accepts takes constant kinds, not ${runtime.describe(kind)} — an accept list describes the control and not the row; rows that take different things are different variants, one cases.case(...) arm each`,
        );
      }
    }
    records().push(wire.tx_set_accepts(this.id, acceptList(kinds)));
    return this;
  }

  /** Declare what this widget MEANS — never how it looks
   * (docs/styling-plan.md D4): kaya.Role.HEADING or its name. Chains. */
  /** This image's bound in points: the picture scales down to fit, its
   * shape kept, and never up (docs/photo-attach-plan.md §2). On the base, as
   * role is, so a stamped image is bounded too. */
  maxWidth(points: number): this {
    records().push(wire.tx_set_max_width(this.id, boundValue("maxWidth", points)));
    return this;
  }

  maxHeight(points: number): this {
    records().push(wire.tx_set_max_height(this.id, boundValue("maxHeight", points)));
    return this;
  }

  role(role: RoleValue | RoleName): this {
    records().push(wire.tx_set_role(this.id, roleValue(role)));
    return this;
  }

  /** Take pasted content here: fn(clip), or fn(...keys, clip) for a
   * stamped copy. Only fires for a widget that declared what it
   * `accepts`. Chains. */
  onPaste(fn: Handler): this {
    app()._register(this, wire.OCC_PASTED, fn);
    return this;
  }

  /** DECLARE what this widget hands over when dragged: a clip in the
   * shapes `copy` takes, plus the operations it allows. App-updated
   * state — re-declare when the payload changes, and declaring NOTHING
   * withdraws it, which is how a same-app move removes its source
   * (docs/dnd-plan.md D1, D2). Chains. */
  draggable(opts: DraggableOptions = {}): this {
    return this._draggable([], opts);
  }

  /** ONE stamped copy's drag declaration (docs/dnd-plan.md §4): the
   * copy's keys, outermost first, then the payload `draggable` takes.
   * The per-row payload an app declares after the row's insert; it
   * overrides the template's own for that copy and follows it through a
   * re-stamp. Chains. */
  draggableAt(keys: Key[], opts: DraggableOptions = {}): this {
    templateZoneOnly(this, "draggableAt");
    return this._draggable(keys, opts);
  }

  private _draggable(keys: Key[], opts: DraggableOptions): this {
    const reps: wire.WireValue[] = [];
    let present = 0;
    let bound = 0;
    const custom = Object.entries(opts.custom ?? {});
    const files = [...(opts.files ?? [])];
    // Append one representation, bound or constant, and say which it
    // was — the slot IS its index in `reps`.
    const slot = (what: string, value: unknown): boolean => {
      const ref = dragSlot(this, keys, what, value);
      if (ref === null) return false;
      bound |= 1 << reps.length;
      reps.push(ref);
      return true;
    };
    for (const [ident, data] of custom) {
      acceptList([ident]);
      reps.push(ident);
      if (!slot("custom bytes", data)) reps.push(new BlobHandle(runtime.registerBlob(data as Uint8Array)));
    }
    for (const picked of files) reps.push(new I64(typeof picked === "number" ? picked : picked.handle));
    if (opts.image !== undefined) {
      present |= wire.CLIP_IMAGE;
      if (!slot("image", opts.image)) reps.push(new BlobHandle(runtime.registerBlob(opts.image as Uint8Array)));
    }
    if (opts.html !== undefined) {
      present |= wire.CLIP_HTML;
      if (!slot("html", opts.html)) reps.push(String(opts.html));
    }
    if (opts.text !== undefined) {
      present |= wire.CLIP_TEXT;
      if (!slot("text", opts.text)) reps.push(String(opts.text));
    }
    const empty = present === 0 && files.length === 0 && custom.length === 0;
    const mask = empty ? 0 : operationMask(opts.operations ?? [OP_COPY]);
    records().push(wire.tx_set_drag_source(this.id, present, files.length, custom.length, mask, keys.length, bound, [...keyPath(keys), ...reps]));
    return this;
  }

  /** DECLARE that this widget receives drops, performing these
   * operations; naming NONE withdraws the declaration. WHAT it takes is
   * its `accepts` list, which must be declared first — a destination has
   * one vocabulary, not two (docs/dnd-plan.md D1). Chains. */
  dropTarget(...operations: string[]): this {
    records().push(wire.tx_set_drop_target(this.id, operationMask(operations), 0, []));
    return this;
  }

  /** ONE stamped copy's drop declaration, `draggableAt`'s twin; the
   * copy's accept list is the template's `accepts`. Chains. */
  dropTargetAt(keys: Key[], ...operations: string[]): this {
    templateZoneOnly(this, "dropTargetAt");
    records().push(wire.tx_set_drop_target(this.id, operationMask(operations), keys.length, keyPath(keys)));
    return this;
  }

  /** Take dropped content here: fn(dropped), the `Dropped` of
   * docs/dnd-plan.md D1. Only fires for a widget that declared
   * `dropTarget` over an `accepts` list, or for a reorderable For's
   * container (D8). Chains. */
  onDrop(fn: Handler): this {
    app()._register(this, wire.OCC_DROPPED, fn);
    return this;
  }

  /** A drag that began here has ended: fn(operation), OP_COPY, OP_MOVE
   * or null for cancelled or refused. Chains. */
  onDragEnded(fn: Handler): this {
    app()._register(this, wire.OCC_DRAG_ENDED, fn);
    return this;
  }

  /** DECLARE the whole drawing on a canvas, replacing whatever was
   * declared before: `chart.draw((d) => {...})`. On a template node the
   * leading keys select ONE stamped copy; with none the drawing every
   * copy is born with (docs/canvas-plan.md §2.1, §3.1). */
  draw(...args: [...Key[], (d: Draw) => void]): void {
    const body = args[args.length - 1];
    if (typeof body !== "function") throw new TypeError("kaya: draw takes its body last: chart.draw((d) => {...})");
    const keys = args.slice(0, -1) as Key[];
    const viewbox = _canvasViewboxes.get(this.id);
    if (viewbox === undefined) {
      throw new Error(
        `kaya: draw() on widget ${this.id} — that is not a canvas this app declared; a drawing is a declaration against the canvas it draws on (docs/canvas-plan.md §2.1)`,
      );
    }
    const d = new Draw(viewbox);
    body(d);
    const [w, h] = d.viewbox;
    const ops = d._ops;
    records().push(wire.tx_set_drawing(this.id, w, h, ops.length, keys.length, [...keyPath(keys), ...ops]));
  }
}

/** A widget handle: a LIVE widget, or a TEMPLATE NODE whose copies'
 * clicks and pastes arrive with the copy's key path. One class for both,
 * `isNode` saying which; the one-shot commands and dynamic prop setters
 * refuse a node, whose declarative spelling is the constructor option. */
export class Widget extends Handle {
  /** True for a template node: declared inside a For or When body. */
  readonly isNode: boolean;

  /** @internal */
  constructor(id: number, isNode: boolean) {
    super(id);
    this.isNode = isNode;
  }

  private _live(what: string): void {
    if (this.isNode) {
      throw new Error(`kaya: ${what} on a template node — a blueprint is declared once and never mutated; the declarative spelling is the constructor option, and a copy's momentary state has no command surface`);
    }
  }

  /** Drop an entry's content now (the field stays authoritative). */
  clear(): void {
    this._live("clear()");
    records().push(wire.tx_widget_command(this.id, wire.COMMAND_CLEAR));
  }

  /** Give this widget the keyboard focus. */
  focus(): void {
    this._live("focus()");
    records().push(wire.tx_widget_command(this.id, wire.COMMAND_FOCUS));
  }

  /** Place this video view's or image's picture in its box another way
   * (docs/media-plan.md §3). */
  fit(fit: Fit): this {
    this._live("fit()");
    records().push(wire.tx_set_fit(this.id, fitValue(fit)));
    return this;
  }

  /** Say what this live image is waiting for now, or bind it to a Signal
   * (docs/network-images-plan.md N2). */
  phase(phase: ImagePhase | Signal<ImagePhase>): this {
    this._live("phase()");
    records().push(phaseRecord(this, phase));
    return this;
  }

  /** Give this video view's box another width:height, whatever the
   * picture's shape (docs/media-plan.md §3). */
  aspect(width: number, height: number): this {
    this._live("aspect()");
    records().push(aspectRecord(this.id, width, height));
    return this;
  }

  /** Show another player in this video view, or none. A player is shown
   * by one video view at a time (docs/media-plan.md §7b). */
  showPlayer(player: Player | null): void {
    this._live("showPlayer()");
    records().push(wire.tx_set_player(this.id, player === null ? 0 : player.id));
  }

  /** Focus this text field and open the platform's emoji picker on it
   * (docs/emoji-picker-plan.md); a chosen emoji arrives as its text change. */
  showEmojiPicker(): void {
    this._live("showEmojiPicker()");
    records().push(wire.tx_widget_command(this.id, wire.COMMAND_EMOJI_PICKER));
  }

  /** Put text into a text widget programmatically: ONE write, after
   * which the user owns the text again. Drops declared ranges and the
   * field's native undo history. Chains. */
  setText(text: string): this {
    this._live("setText()");
    records().push(wire.tx_set_text(this.id, textValue("setText", text)));
    notePlainText(this.id, text);
    app()._mirrorText(this.id, text);
    return this;
  }

  /** DECLARE this textarea's decorated ranges (UTF-8 BYTE offsets —
   * search the bytes, `Buffer.indexOf`, and the offsets are kaya's by
   * construction), replacing whatever was declared before; an empty set
   * is the clear. */
  highlightRanges(ranges: readonly (readonly [number, number])[]): this {
    this._live("highlightRanges()");
    const flat: wire.WireValue[] = [];
    for (const span of ranges) {
      const [start, stop] = textRange("highlightRanges", span);
      flat.push(new I64(start), new I64(stop));
    }
    records().push(wire.tx_highlight_ranges(this.id, flat.length / 2, flat));
    return this;
  }

  /** Put this textarea's selection at one range (an empty range is a
   * caret). Refused while the user is composing, in every backend. */
  selectRange(span: readonly [number, number]): this {
    this._live("selectRange()");
    const [start, stop] = textRange("selectRange", span);
    records().push(wire.tx_select_range(this.id, start, stop));
    return this;
  }

  /** Scroll this textarea so a range is inside the viewport. */
  revealRange(span: readonly [number, number]): this {
    this._live("revealRange()");
    const [start, stop] = textRange("revealRange", span);
    records().push(wire.tx_reveal_range(this.id, start, stop));
    return this;
  }

  /** Scroll the For declared in this container so the row keyed `key` has
   * its top at the viewport's top, clamped at the content's end; a key no
   * row holds moves nothing (docs/scroll-to-plan.md S1-S3). */
  scrollToRow(key: Key): void {
    this._live("scrollToRow()");
    records().push(wire.tx_scroll_to_row(this.id, keyValue(key)));
  }

  // The rich document surface (docs/rich-text-plan.md R1); `rich()`
  // declares the widget and carries no _live guard, since a template
  // declares it too.

  /** Replace this `rich` textarea's WHOLE document — text and runs in one
   * write. A CONFIGURATION WRITE: it echoes nothing and, like setText, it
   * spends the field's native undo history (docs/undo-plan.md D7). The
   * app's own Document is seeded from it. */
  setDocument(document: Document): this {
    this._live("setDocument()");
    app()._seedDocument(this.id, document);
    records().push(wire.tx_set_rich_text(this.id, document.runs.length, flatRuns(document.runs), document.text));
    return this;
  }

  /** One edit into this `rich` textarea — the app's own or a
   * collaborator's: replace `start..end` with the edit's text and its
   * runs, the selection kept by R5's rule. Echoes nothing, never resets
   * undo, and is HELD rather than refused while an input method is
   * composing. THE APP'S DOCUMENT TAKES IT AS IT IS SENT, while the widget
   * and the core's mirror take it when the composition ends
   * (docs/rich-text-plan.md §7). */
  applyEdit(edit: Edit): this {
    this._live("applyEdit()");
    app()._absorbEdit(this.id, edit.range, edit.inserted, edit.runs);
    records().push(wire.tx_apply_edit(this.id, edit.range[0], edit.range[1], edit.runs.length, flatRuns(edit.runs), edit.inserted));
    return this;
  }

  /** Format this `rich` textarea's CURRENT SELECTION through the widget's
   * own act — what a toolbar button sends. Over a collapsed selection the
   * attribute is armed for the next keystroke instead and nothing is
   * answered until it; the widget reports the range it formatted to
   * `onFormat`, which is how the document moves. */
  format(name: string, value: string | boolean = true): this {
    this._live("format()");
    records().push(wire.tx_format_text(this.id, 0, 0, 0, 0, [String(name), markValue("format value", value)]));
    return this;
  }

  /** Take an attribute off this textarea's current selection. */
  unformat(name: string): this {
    this._live("unformat()");
    records().push(wire.tx_format_text(this.id, 1, 0, 0, 0, [String(name), ""]));
    return this;
  }

  // The named acts (docs/rich-text-plan.md §18): each is `format` with its
  // name, over this widget's own selection; removal stays `unformat` and
  // the block kinds stay `setBlock`.

  /** Bold this textarea's current selection — `format("bold")` under its
   * own name, what a toolbar button sends. */
  bold(): this {
    return this.format("bold");
  }

  /** Italicize the current selection. */
  italic(): this {
    return this.format("italic");
  }

  /** Underline the current selection. */
  underline(): this {
    return this.format("underline");
  }

  /** Strike the current selection through. */
  strike(): this {
    return this.format("strike");
  }

  /** Make the current selection monospaced code. */
  code(): this {
    return this.format("code");
  }

  /** Make the current selection a link to `url`. */
  link(url: string): this {
    return this.format("link", url);
  }

  /** One attribute over a BYTE RANGE of this document, the selection left
   * exactly where the user put it (docs/rich-text-plan.md §17). A DOCUMENT
   * WRITE like applyEdit rather than a toolbar act: nothing is echoed and
   * `onFormat` hears nothing, so the app's own Document takes it HERE, as
   * it is sent. A rich LABEL takes it too. A paragraph attribute covers the
   * range's whole paragraphs, and its absence (`body`, `none`, `0`,
   * `start`) removes (docs/rich-document-plan.md §11). */
  formatRange(span: Span, name: string, value: string | boolean = true): this {
    this._live("formatRange()");
    const attr = String(name);
    const at = app()._rangedActBounds(this.id, textRange("formatRange", span), attr);
    const text = canonicalValue(attr, markValue("format value", value));
    const removed = ABSENT_VALUES.get(attr) === text;
    app()._absorbFormat(this.id, at, attr, removed ? null : text);
    records().push(wire.tx_format_text(this.id, removed ? 1 : 0, 1, at[0], at[1], [attr, removed ? "" : text]));
    return this;
  }

  /** formatRange's removal: take an attribute off a byte range, the
   * selection untouched. */
  unformatRange(span: Span, name: string): this {
    this._live("unformatRange()");
    const attr = String(name);
    const at = app()._rangedActBounds(this.id, textRange("unformatRange", span), attr);
    app()._absorbFormat(this.id, at, attr, null);
    records().push(wire.tx_format_text(this.id, 1, 1, at[0], at[1], [attr, ""]));
    return this;
  }

  /** Make the selection's whole paragraphs `kind` (kaya.Block); `body`
   * clears. */
  setBlock(kind: BlockName): this {
    return this.format("block", blockValue(kind));
  }

  /** Make the selection's paragraphs list items of `kind` (a heading or a
   * code block becomes body); ListKind.NONE ends the list. The core
   * answers through `onFormat` (docs/rich-document-plan.md §6, §11). */
  setList(kind: ListKindName): this {
    return this.format("list", oneOf<ListKindName>("list kind", LIST_NAMES, kind));
  }

  /** One level deeper for each of the selection's paragraphs, to 8. */
  indent(): this {
    return this.format("indent", "+1");
  }

  /** One level shallower for each of the selection's paragraphs. */
  outdent(): this {
    return this.format("indent", "-1");
  }

  setParagraphAlign(align: ParagraphAlignName): this {
    return this.format("align", oneOf<ParagraphAlignName>("paragraph alignment", PARAGRAPH_ALIGN_NAMES, align));
  }

  /** Check or uncheck the selection's checklist items. */
  checkItems(on: boolean): this {
    return on ? this.format("checked") : this.unformat("checked");
  }

  /** The selection's text in `#RRGGBB` as it reads on a light page;
   * automatic ink is `unformat("color")` (RD4). */
  color(rgb: string): this {
    return this.format("color", String(rgb).toUpperCase());
  }

  /** The selection highlighted in `color`; removal is
   * `unformat("highlight")`, as automatic ink is of `color`
   * (docs/highlight-plan.md H7). */
  highlight(color: HighlightColorName): this {
    return this.format("highlight", oneOf<HighlightColorName>("highlight colour", HIGHLIGHT_NAMES, color));
  }

  /** Present the platform's own colour picker over the selection; each
   * colour the user commits arrives as a `color` act through `onFormat`
   * (docs/rich-document-plan.md §5). */
  pickTextColor(): this {
    this._live("pickTextColor()");
    records().push(wire.tx_widget_command(this.id, wire.COMMAND_TEXT_COLOR));
    return this;
  }

  /** Whether this `ownUndo` textarea's app has something to undo — what
   * Edit>Undo's enablement reads while it is focused
   * (docs/rich-text-plan.md R6, §14). */
  canUndo(on: boolean): this {
    this._live("canUndo()");
    records().push(wire.tx_set_can_undo(this.id, Boolean(on)));
    return this;
  }

  /** Redo's twin. */
  canRedo(on: boolean): this {
    this._live("canRedo()");
    records().push(wire.tx_set_can_redo(this.id, Boolean(on)));
    return this;
  }

  /** This `rich` textarea's document, as this binding has folded it from
   * the deltas (docs/rich-text-plan.md R1) — a copy, so writing to it
   * moves nothing. Empty until the first write or edit. */
  document(): Document {
    if (this.isNode) {
      throw new Error("kaya: document() on a template node — a stamped copy's document is a FIELD of its row, declared `textarea({document: row.body})` and read off the row (docs/rich-text-plan.md §19)");
    }
    return app()._document(this.id);
  }

  /** This widget's flex weight within its row/column (the dynamic path;
   * the constructor's `grow` is the declarative one). */
  grow(weight: number): this {
    this._live("grow()");
    records().push(wire.tx_set_grow(this.id, Number(weight)));
    return this;
  }

  /** This container's cross-axis child placement (kaya.Align or its
   * name). Containers only; baseline is rows-only. */
  align(mode: AlignValue | AlignName): this {
    this._live("align()");
    records().push(wire.tx_set_align(this.id, alignValue(mode)));
    return this;
  }

  /** This row or column filled with a platform tint (kaya.Tint or its
   * name): kaya chooses the fill, the corner radius, the inset (unless one
   * was set) and the foreground inside (docs/tints-plan.md T2). */
  /** This textarea is one line tall at rest and grows with its text to
   * `lines` lines, then scrolls (docs/grow-lines-plan.md). */
  symbol(symbol: SymbolValue | SymbolName): this {
    this._live("symbol()");
    records().push(wire.tx_set_symbol(this.id, symbolValue(symbol)));
    return this;
  }

  /** This textarea numbers its logical lines in a gutter beside the text
   * (docs/code-surface-plan.md G1). Chains. */
  lineNumbers(on = true): this {
    this._live("lineNumbers()");
    records().push(wire.tx_set_line_numbers(this.id, on));
    return this;
  }

  maxLines(lines: number): this {
    this._live("maxLines()");
    records().push(wire.tx_set_max_lines(this.id, Number(lines)));
    return this;
  }

  filled(tint: TintValue | TintName): this {
    this._live("filled()");
    records().push(wire.tx_set_filled(this.id, tintValue(tint)));
    return this;
  }

  /** This label's standalone tint, rewritten (docs/styling-pass-plan.md Y7). */
  tint(tint: TintValue | TintName): this {
    this._live("tint()");
    records().push(wire.tx_set_tint(this.id, tintValue(tint)));
    return this;
  }

  /** This container's arrangement direction (kaya.Axis or its name) —
   * the user-driven orientation toggle (docs/adaptive-layout-plan.md
   * D2) — or the direction a scroll scrolls (docs/hscroll-plan.md). */
  axis(mode: AxisValue | AxisName): this {
    this._live("axis()");
    records().push(wire.tx_set_axis(this.id, axisValue(mode)));
    return this;
  }

  /** This container's inter-child gap (main axis, DIP; default 8). */
  spacing(gap: number): this {
    this._live("spacing()");
    records().push(wire.tx_set_spacing(this.id, Number(gap)));
    return this;
  }

  /** This container's own padding: one value for all four sides, or
   * `[vertical, horizontal]` (docs/styling-plan.md D3). Live-only: a
   * blueprint is declared once, and a template's inset is the constructor
   * option. */
  inset(pad: Inset): this {
    this._live("inset()");
    setInset(this, pad);
    return this;
  }

  /** The context anchor. LIVE: the body declares the command vocabulary
   * scoped to this NOUN (no shortcuts here). TEMPLATE NODE: attach a
   * live-zone-built catalog, each activation carrying that copy's key
   * path; an item takes exactly ONE anchor. */
  contextMenu(catalog: ContextCatalog): this;
  contextMenu<T = void>(body: (anchor: Widget) => T): T;
  contextMenu<T = void>(bodyOrCatalog: ((anchor: Widget) => T) | ContextCatalog): this | T {
    if (bodyOrCatalog instanceof ContextCatalog) {
      if (!this.isNode) {
        throw new TypeError("kaya: a live widget's context menu is declared in place — widget.contextMenu(() => {...}); a catalog attaches to a template node");
      }
      if (bodyOrCatalog._attached) throw new Error("kaya: a context catalog takes exactly one anchor");
      bodyOrCatalog._attached = true;
      bodyOrCatalog._owner = _forCollections[_forCollections.length - 1] ?? null;
      for (const root of bodyOrCatalog._roots) records().push(wire.tx_context_attach_node(this.id, root));
      return this;
    }
    if (this.isNode) {
      throw new TypeError("kaya: a template node's context menu is a catalog built in the live zone (kaya.contextCatalog) and attached with node.contextMenu(catalog)");
    }
    return new MenuScope(["widget", this.id], false).run(bodyOrCatalog, this);
  }

  /** After `contextMenu(catalog)`: on each stamped copy, `item` reads that
   * row's own string field (`node.contextLabel(star, row.mark)`,
   * docs/media-player-plan.md M26), followed when the field changes. */
  contextLabel(item: MenuItem, field: FieldRef | Element): this {
    if (!this.isNode) {
      throw new TypeError("kaya: a live widget's context item has no row — its label is a constant or a signal (item.label)");
    }
    let level: number;
    let index: number;
    if (field instanceof FieldRef) {
      level = field._level();
      index = field._index;
    } else if (field instanceof Element) {
      level = field._level();
      index = 0;
    } else {
      throw new TypeError("kaya: a context item's per-row label is the row's own field (row.mark), not a constant or a signal — a constant label is the item's own (docs/media-player-plan.md M26)");
    }
    records().push(wire.tx_context_label_node(this.id, item.id, level, index));
    return this;
  }
}

/** The element of an enclosing For over a SCALAR collection: the value
 * itself, bindable wherever a text source goes. A record collection's
 * row is a Row<S> of FieldRefs instead. */
export class Element {
  /** @internal */ readonly _forIndex: number;
  /** @internal */ readonly _coll: Collection<unknown, unknown>;

  /** @internal */
  constructor(forIndex: number, coll: Collection<unknown, unknown>) {
    this._forIndex = forIndex;
    this._coll = coll;
  }

  /** @internal */
  _level(): number {
    return _forStack.length - 1 - this._forIndex;
  }
}

/** One field of an element: index plus level, ready to bind. */
export class FieldRef {
  /** @internal */ readonly _element: Element | CaseElement;
  /** @internal */ readonly _index: number;
  /** @internal The schema token: a CivilDate field and an Int one share
   * the I64 tag, so nothing below this can tell them apart. */
  readonly _token: Token | null;

  /** @internal */
  constructor(element: Element | CaseElement, index: number, token: Token | null = null) {
    this._element = element;
    this._index = index;
    this._token = token;
  }

  /** @internal */
  _level(): number {
    return this._element._level();
  }
}

/** The row tracer for a record collection: an Element carrying one
 * FieldRef getter per schema field. */
function rowTracer(forIndex: number, coll: Collection<unknown, unknown>, spec: Variant): Element {
  const element = new Element(forIndex, coll);
  for (const [name, index] of spec.fields ?? []) {
    Object.defineProperty(element, name, {
      enumerable: true,
      get: () => {
        guardTracerEscape();
        return new FieldRef(element, index, spec.tokens[index] ?? null);
      },
    });
  }
  return element;
}

/** The eliminator over a sum collection: one `cases.case(Ctor, (el) =>
 * ...)` per constructor, in any order. The scene holds the arms to
 * TOTALITY at declaration; an empty body renders one as nothing. */
export class Cases {
  private readonly _forIndex: number;
  private readonly _coll: Collection<unknown, unknown>;

  /** @internal */
  constructor(forIndex: number, coll: Collection<unknown, unknown>) {
    this._forIndex = forIndex;
    this._coll = coll;
  }

  case<S extends Schema>(ctor: RecordType<S>, body: (el: Row<S>) => void): void {
    const variant = this._coll._variants.findIndex((v) => v.ctor === ctor);
    if (variant < 0) throw new TypeError(`kaya: ${ctor.name} is not a constructor of this collection's union`);
    records().push(wire.tx_variant_case(variant));
    const spec = this._coll._variants[variant]!;
    const el = new CaseElement(this._forIndex, this._coll, variant);
    for (const [name, index] of spec.fields ?? []) {
      Object.defineProperty(el, name, {
        enumerable: true,
        get: () => {
          guardTracerEscape();
          return new FieldRef(el, index);
        },
      });
    }
    body(el as unknown as Row<S>);
  }
}

/** The element proxy refined to one constructor. */
export class CaseElement {
  /** @internal */ readonly _forIndex: number;
  /** @internal */ readonly _coll: Collection<unknown, unknown>;
  /** @internal */ readonly _variant: number;

  /** @internal */
  constructor(forIndex: number, coll: Collection<unknown, unknown>, variant: number) {
    this._forIndex = forIndex;
    this._coll = coll;
    this._variant = variant;
  }

  /** @internal */
  _level(): number {
    return _forStack.length - 1 - this._forIndex;
  }
}

// ---------------------------------------------------------- collections

export type Key = string | number;

/** One constructor's wire shape: the record type, its wire-typed fields
 * in declaration order, and precompiled encoders. ctor null is the
 * scalar. */
class Variant {
  readonly ctor: RecordType | null;
  readonly fields: Map<string, number> | null;
  readonly names: string[];
  readonly schema: number[];
  readonly tokens: Token[];
  readonly encoders: ((v: unknown, name: string) => wire.WireValue)[];
  readonly decoders: ((v: wire.Decoded | Uint8Array) => unknown)[];

  constructor(ctor: RecordType | null) {
    this.ctor = ctor;
    this.names = [];
    this.schema = [];
    this.tokens = [];
    this.encoders = [];
    this.decoders = [];
    if (ctor === null) {
      this.fields = null;
      this.schema.push(wire.VALUE_STR);
      this.encoders.push((v, name) => {
        if (typeof v !== "string") throw new TypeError(`kaya: a scalar collection holds strings, not ${runtime.describe(v)} (${name})`);
        return v;
      });
      this.decoders.push((v) => v);
      return;
    }
    this.fields = new Map();
    for (const [name, token] of Object.entries(ctor.schema)) {
      const tag = wireTag(token, name);
      this.fields.set(name, this.schema.length);
      this.names.push(name);
      this.schema.push(tag);
      this.tokens.push(token);
      this.encoders.push(fieldEncoder(token, tag, ctor.name));
      this.decoders.push(fieldDecoder(token));
    }
  }
}

function fieldDecoder(token: Token): (v: wire.Decoded | Uint8Array) => unknown {
  if (token === CivilDate) return (v) => civilDate(v as number);
  if (token === CivilTime) return (v) => civilTime(v as number);
  if (token === Color) return (v) => Color.fromHex(v as number);
  if (token === ImagePhase) return (v) => ImagePhase._of(Number(v));
  if (token === Tint) return (v) => Number(v);
  if (token === Symbol_) return (v) => Number(v);
  // A row's player (docs/media-plan.md §7b): its id, 0 for none.
  if (token === Player) return (v) => (Number(v) === 0 ? null : (app()._players.get(Number(v)) ?? new Player(Number(v))));
  if (token === Document) return (v) => documentOfBytes(v as Uint8Array);
  return (v) => v;
}

function fieldEncoder(token: Token, tag: number, type: string): (v: unknown, name: string) => wire.WireValue {
  const refuse = (v: unknown, name: string, want: string): never => {
    throw new TypeError(`kaya: ${type}.${name} is a ${want} field and got ${runtime.describe(v)}`);
  };
  if (token === CivilDate) return (v, name) => new wire.I64(wire.pack_date(...dateParts(`${type}.${name}`, v)));
  if (token === CivilTime) return (v, name) => new wire.I64(wire.pack_time(...timeParts(`${type}.${name}`, v)));
  if (token === Color) return (v, name) => (v instanceof Color ? new wire.I64(v.hex()) : refuse(v, name, "kaya.Color"));
  if (token === ImagePhase) return (v, name) => (v instanceof ImagePhase ? new wire.I64(v._wire) : refuse(v, name, "kaya.ImagePhase"));
  if (token === Tint) return (v, name) => (typeof v === "number" && Object.values(Tint).includes(v as TintValue) ? new wire.I64(v) : refuse(v, name, "kaya.Tint"));
  if (token === Symbol_) return (v, name) => (typeof v === "number" && Object.values(Symbol_).includes(v as SymbolValue) ? new wire.I64(v) : refuse(v, name, "kaya.Symbol"));
  if (token === Player) return (v, name) => (v === null ? new wire.I64(0) : v instanceof Player ? new wire.I64(v.id) : refuse(v, name, "kaya.Player or null"));
  // A Document field IS a Blob field carrying `documentBytes`' list (§19).
  if (token === Document) return (v, name) => (v instanceof Document ? new BlobHandle(runtime.registerBlob(documentBytes(v))) : refuse(v, name, "kaya.Document"));
  switch (tag) {
    case wire.VALUE_STR:
      return (v, name) => (typeof v === "string" ? v : refuse(v, name, "string"));
    case wire.VALUE_BOOL:
      return (v, name) => (typeof v === "boolean" ? v : refuse(v, name, "boolean"));
    case wire.VALUE_F64:
      return (v, name) => (typeof v === "number" ? v : refuse(v, name, "number"));
    case wire.VALUE_I64:
      return (v, name) => (typeof v === "number" && Number.isSafeInteger(v) ? new I64(v) : refuse(v, name, "kaya.Int (safe integer)"));
    case wire.VALUE_BLOB:
      // At encode time: handles are single-submit, so every mutation
      // carrying a blob field re-registers.
      return (v, name) => (v instanceof Uint8Array ? new BlobHandle(runtime.registerBlob(v)) : refuse(v, name, "Uint8Array"));
    default:
      throw new Error(`kaya: no encoder for wire type ${tag}`);
  }
}

/** The header bar's sort indicator (docs/tables-plan.md): which column
 * shows it, in which direction — the GUEST's declaration, re-sent after
 * it handles a sort request. The platform never sorts. */
export class Sort {
  readonly sorted: number;
  readonly direction: number;

  private constructor(sorted: number, direction: number) {
    this.sorted = sorted;
    this.direction = direction;
  }

  /** Ascending on `column` (0-based, in the declared order). */
  static asc(column: number): Sort {
    return new Sort(column, 0);
  }

  /** Descending on `column`. */
  static desc(column: number): Sort {
    return new Sort(column, 1);
  }

  /** The no-indicator bar (the wire's u32 none-sentinel). */
  static readonly NONE: Sort = new Sort(0xffff_ffff, 0);
}

/** A draft scope for bulk mutation (`coll.change((d) => ...)`): `set`
 * inserts or updates (resolved from the model), `delete` removes, reads
 * see the draft's own writes. Each operation records its patch
 * immediately; THE SCOPE IS SYNTAX, NOT A BARRIER. */
export class Draft<E> {
  private readonly _bound: BoundCollection<E, unknown>;

  /** @internal */
  constructor(bound: BoundCollection<E, unknown>) {
    this._bound = bound;
  }

  set(key: Key, value: E): void {
    if (this._bound._mirror().has(key)) this._bound.update(key, value);
    else this._bound.insert(key, value);
  }

  delete(key: Key): void {
    this._bound.remove(key);
  }

  get(key: Key): E | undefined {
    guardMirrorRead("draft reads");
    return this._bound._mirror().get(key);
  }

  has(key: Key): boolean {
    guardMirrorRead("draft membership");
    return this._bound._mirror().has(key);
  }
}

/** One instance of a collection: the table inside the copy selected by
 * `path` (the empty path for a live-zone collection). */
/** `patch`'s options: `when` is N7's guard (docs/network-images-plan.md). */
export type PatchOptions<E> = { when?: Partial<E> };

/** A guard's equality on the mirror, as the core compares: bytes by
 * content, every other field by its wire value. */
function sameField(spec: Variant, at: number, name: string, held: unknown, want: unknown): boolean {
  if (spec.schema[at] === wire.VALUE_BLOB) {
    return held instanceof Uint8Array && want instanceof Uint8Array ? Buffer.from(held).equals(Buffer.from(want)) : held === want;
  }
  const a = spec.encoders[at]!(held, name);
  const b = spec.encoders[at]!(want, name);
  return a instanceof I64 ? b instanceof I64 && a.value === b.value : a === b;
}

export class BoundCollection<E, R> {
  /** @internal */ readonly _owner: Collection<E, R>;
  /** @internal */ readonly _path: Key[];

  /** @internal */
  constructor(owner: Collection<E, R>, path: Key[]) {
    this._owner = owner;
    this._path = path;
  }

  /** @internal */
  _mirror(): Map<Key, E> {
    journalInstances(this._owner as Collection<unknown, unknown>);
    const key = pathKey(this._path);
    let table = this._owner._instances.get(key) as Map<Key, E> | undefined;
    if (table === undefined) {
      table = new Map();
      this._owner._instances.set(key, table as Map<unknown, unknown>);
    }
    return table;
  }

  /** @internal */
  _encode(value: E): [number, wire.WireValue[]] {
    const [variant, spec] = this._owner._variantFor(value);
    if (spec.fields === null) return [variant, [spec.encoders[0]!(value, "value")]];
    const fields: wire.WireValue[] = [];
    for (let i = 0; i < spec.names.length; i++) {
      const name = spec.names[i]!;
      fields.push(spec.encoders[i]!((value as Record<string, unknown>)[name], name));
    }
    return [variant, fields];
  }

  /** A signal the binding recomputes from this collection's entries after
   * every mutation, batched into the same transaction. The function is
   * pure presentation: entries (a Map, insertion order) in, one value out. */
  derive<U extends string | number | boolean>(compute: (entries: Map<Key, E>) => U): Signal<U> {
    if (this._path.length > 0) throw new Error("kaya: derive on the collection itself, not an instance — drop the at()");
    const derived = new CollectionDerived<E, U>(app()._next("signal"), this, compute);
    app()._signals.set(derived.id, derived as Signal<unknown>);
    records().push(wire.tx_create_signal(derived.id, signalValue("a derived signal", derived._mirror)));
    const list = this._owner._derived;
    list.push(derived as unknown as CollectionDerived<unknown, unknown>);
    journalOnce(["derive", derived], () => {
      const at = list.indexOf(derived as unknown as CollectionDerived<unknown, unknown>);
      if (at >= 0) list.splice(at, 1);
    });
    return derived;
  }

  /** @internal */
  _recomputeDerived(): void {
    // Deriveds hang off root handles, so nested-instance mutations
    // cannot change their input.
    if (this._path.length === 0) for (const derived of this._owner._derived) derived._recompute();
  }

  /** Re-declare this collection instance's header bar after sorting. */
  setColumns(titles: readonly string[], opts: { sort?: Sort } = {}): void {
    const handle = this._owner._forHandle;
    if (handle === null) {
      throw new Error("kaya: setColumns before columns() — the header bar is declared with the For, then re-declared here");
    }
    const sort = opts.sort ?? Sort.NONE;
    records().push(wire.tx_set_column_headers(handle, sort.sorted, sort.direction, titles.length, this._path.length, [...keyPath(this._path), ...titles]));
  }

  /** @internal An explicit key, shown to the minter on its way into the
   * table: a numeric key at or above the counter carries it up. */
  _absorbKey(key: Key): void {
    if (typeof key !== "number" || !Number.isInteger(key)) return;
    const path = pathKey(this._path);
    if (key > (this._owner._fresh.get(path) ?? 0)) this._owner._fresh.set(path, key);
  }

  insert(key: Key, value: E): void {
    const [variant, fields] = this._encode(value);
    this._absorbKey(key);
    records().push(wire.tx_collection_insert(this._owner._id, keyPath(this._path), keyValue(key), variant, fields));
    this._mirror().set(key, value);
    this._recomputeDerived();
  }

  /** Insert a record under a key the binding authors, and hand the key
   * back. One counter per collection instance, starting at 0; a fresh key
   * is fresh forever, since the counter sits outside the rollback journal
   * on purpose (docs/fresh-key-plan.md). */
  insertFresh(value: E): number {
    const path = pathKey(this._path);
    const key = (this._owner._fresh.get(path) ?? 0) + 1;
    this._owner._fresh.set(path, key);
    this.insert(key, value);
    return key;
  }

  update(key: Key, value: E): void {
    const [variant, fields] = this._encode(value);
    records().push(wire.tx_collection_update(this._owner._id, keyPath(this._path), keyValue(key), variant, fields));
    this._mirror().set(key, value);
    this._recomputeDerived();
  }

  /** Field-level deltas: `todos.patch(k, {done: true})` sends one
   * update_field per field and mutates the model entry in place. On a sum
   * the entry's CURRENT CONSTRUCTOR is the witness — a field it lacks
   * throws here.
   *
   * `{ when: { artUrl: url } }` makes it the CONDITIONAL write
   * (docs/network-images-plan.md N7): one record, applied only while row
   * `key` exists and that field still holds that value, and otherwise
   * nothing, with no error — a late result for a row that was removed or
   * has moved on drops. */
  patch(key: Key, fields: Partial<E>, opts: PatchOptions<E> = {}): void {
    if (opts.when !== undefined) {
      this._patchIf(key, fields, opts.when);
      return;
    }
    const entry = this._mirror().get(key);
    if (entry === undefined) throw new Error(`kaya: patch of missing key ${JSON.stringify(key)}`);
    const [variant, spec] = this._owner._variantFor(entry);
    if (spec.fields === null) throw new TypeError("kaya: patch() needs a record collection");
    for (const [name, value] of Object.entries(fields)) {
      const index = spec.fields.get(name);
      if (index === undefined) throw new Error(`kaya: ${spec.ctor?.name ?? "the record"} has no wire field ${JSON.stringify(name)}`);
      records().push(
        wire.tx_collection_update_field(this._owner._id, keyPath(this._path), keyValue(key), index, variant, spec.encoders[index]!(value, name)),
      );
      (entry as Record<string, unknown>)[name] = value;
    }
    this._recomputeDerived();
  }

  /** @internal */
  _patchIf(key: Key, fields: Partial<E>, when: Partial<E>): void {
    const guards = when === null || typeof when !== "object" ? [] : Object.entries(when);
    if (guards.length !== 1) {
      throw new TypeError("kaya: when names ONE field and the value it must still hold — { when: { artUrl: url } } (docs/network-images-plan.md N7)");
    }
    const [guardName, guardValue] = guards[0]!;
    const changes = Object.entries(fields);
    const names = [guardName, ...changes.map(([name]) => name)];
    const owner = this._owner;
    const entry = this._mirror().get(key);
    const held = entry === undefined ? null : owner._variantFor(entry);
    const shapes: [number, Variant][] = [...(held === null ? [] : [held]), ...owner._variants.map((v, i): [number, Variant] => [i, v])];
    const shape = shapes.find(([, spec]) => spec.fields !== null && names.every((n) => spec.fields!.has(n)));
    if (shape === undefined) {
      throw new Error(
        `kaya: no record of this collection has every field ${names.map((n) => JSON.stringify(n)).join(", ")} — a conditional patch guards on one of the row's fields and writes others`,
      );
    }
    const [variant, spec] = shape;
    const at = spec.fields!.get(guardName)!;
    const indices = changes.map(([name]) => spec.fields!.get(name)!);
    records().push(
      wire.tx_collection_patch_if(
        owner._id,
        keyPath(this._path),
        keyValue(key),
        at,
        variant,
        spec.encoders[at]!(guardValue, guardName),
        indices.map((i) => new I64(i)),
        changes.map(([name, value], i) => spec.encoders[indices[i]!]!(value, name)),
      ),
    );
    const holds = entry !== undefined && held !== null && held[0] === variant && sameField(spec, at, guardName, (entry as Record<string, unknown>)[guardName], guardValue);
    if (holds) {
      for (const [name, value] of changes) (entry as Record<string, unknown>)[name] = value;
      this._recomputeDerived();
    }
  }

  /** Reposition an entry before another's key. Keys, never indices; a
   * missing key or anchor throws, and moving before itself is a no-op. */
  moveBefore(key: Key, anchor: Key): void {
    this._move(key, [anchor]);
  }

  moveToEnd(key: Key): void {
    this._move(key, []);
  }

  moveToFront(key: Key): void {
    const keys = [...this._mirror().keys()];
    if (keys.length === 0) throw new Error(`kaya: move of missing key ${JSON.stringify(key)}`);
    this._move(key, [keys[0]!]);
  }

  moveAfter(key: Key, anchor: Key): void {
    const keys = [...this._mirror().keys()];
    if (!keys.includes(key)) throw new Error(`kaya: move of missing key ${JSON.stringify(key)}`);
    if (!keys.includes(anchor)) throw new Error(`kaya: move after missing key ${JSON.stringify(anchor)}`);
    if (key === anchor) return;
    const at = keys.indexOf(anchor);
    const succ = at + 1 < keys.length ? keys[at + 1] : undefined;
    if (succ === key) return;
    this._move(key, succ === undefined ? [] : [succ]);
  }

  private _move(key: Key, before: Key[]): void {
    const mirror = this._mirror();
    if (!mirror.has(key)) throw new Error(`kaya: move of missing key ${JSON.stringify(key)}`);
    if (before.length > 0 && !mirror.has(before[0]!)) throw new Error(`kaya: move before missing key ${JSON.stringify(before[0])}`);
    if (before.length > 0 && before[0] === key) return;
    records().push(wire.tx_collection_move(this._owner._id, keyPath(this._path), keyValue(key), keyPath(before)));
    const value = mirror.get(key) as E;
    mirror.delete(key);
    if (before.length > 0) {
      const anchor = before[0]!;
      const tail = [...mirror.entries()];
      const cut = tail.findIndex(([k]) => k === anchor);
      for (const [k] of tail.slice(cut)) mirror.delete(k);
      mirror.set(key, value);
      for (const [k, v] of tail.slice(cut)) mirror.set(k, v);
    } else {
      mirror.set(key, value);
    }
    this._recomputeDerived();
  }

  remove(key: Key): void {
    records().push(wire.tx_collection_remove(this._owner._id, keyPath(this._path), keyValue(key)));
    this._mirror().delete(key);
    this._recomputeDerived();
    // The core tears down the copy, taking descendant collection
    // instances with it; the mirrors follow.
    const prefix = [...this._path, key];
    for (const child of this._owner._children) child._purge(prefix);
  }

  /** A draft scope for bulk mutation; see Draft. */
  change(body: (d: Draft<E>) => void): void {
    body(new Draft(this));
  }

  /** The entry's current value — the model's copy. Transition code only;
   * template position throws. */
  get(key: Key): E | undefined {
    guardMirrorRead("get()");
    return this._mirror().get(key);
  }

  /** The model: what this guest wrote, in insertion order. */
  items(): [Key, E][] {
    guardMirrorRead("items()");
    return [...this._mirror().entries()];
  }

  keys(): Key[] {
    guardMirrorRead("keys()");
    return [...this._mirror().keys()];
  }

  get size(): number {
    guardMirrorRead("size");
    return this._mirror().size;
  }

  has(key: Key): boolean {
    guardMirrorRead("membership");
    return this._mirror().has(key);
  }
}

function pathKey(path: readonly Key[]): string {
  return JSON.stringify(path);
}

/** The configured spelling of the ordinary For loop, and the table one. */
export type RowsOptions = {
  grow?: number;
  align?: AlignValue | AlignName;
  a11yId?: Bindable | string;
  /** Every stamped row drags within this collection; the landing arrives
   * at `onDrop` on the For's own container, with the moved row's key in
   * the clip and the row it landed on as the anchor (docs/dnd-plan.md D8). */
  reorderable?: boolean;
  onDrop?: Handler;
};
/** The clip a drag hands over, in `copy`'s own shape, plus the
 * operations the source allows (docs/dnd-plan.md D1). INSIDE A FOR'S
 * BODY a representation may be the ROW'S OWN FIELD instead of a
 * constant, the way `label({ bind: row.title })` binds; every stamped
 * copy resolves it from its own record (docs/dnd-plan.md §4). */
export type DraggableOptions = {
  text?: string | FieldRef;
  html?: string | FieldRef;
  image?: Uint8Array | FieldRef;
  files?: readonly (PickedFile | number)[];
  custom?: Readonly<Record<string, Uint8Array | FieldRef>>;
  operations?: readonly string[];
};
export type ColumnsOptions = RowsOptions & { sort?: Sort; onSort?: Handler };

/** `rows()`'s loop, carrying the For's OWN container widget — what a
 * `scrollToRow` addresses (docs/scroll-to-plan.md S1). */
export type Rows<R> = Iterable<R> & { readonly container: Widget };

export class Collection<E, R> extends BoundCollection<E, R> {
  /** @internal */ readonly _id: number;
  /** @internal */ readonly _instances = new Map<string, Map<unknown, unknown>>();
  /** @internal */ readonly _children: Collection<unknown, unknown>[] = [];
  /** @internal */ readonly _derived: CollectionDerived<unknown, unknown>[] = [];
  /** @internal */ readonly _fresh = new Map<string, number>();
  /** @internal */ readonly _variants: Variant[];
  /** @internal */ _forHandle: number | null = null;

  /** @internal */
  constructor(id: number, types: RecordType[] | null) {
    super(null as unknown as Collection<E, R>, []);
    // The owner is this very object; the base class's field is set
    // through the writable slot so the two are one.
    (this as { _owner: Collection<E, R> })._owner = this;
    this._id = id;
    this._variants = types === null ? [new Variant(null)] : types.map((t) => new Variant(t));
  }

  /** The tracing tier: in template position, `for (const t of todos)`
   * traces to a For — the loop body runs once, authoring the blueprint.
   * (Transition code iterates the model: items().) */
  [Symbol.iterator](): Iterator<R> {
    if (!(_recording || _tplDepth > 0)) {
      throw new TypeError("kaya: `for (const t of coll)` is template tracing, record time only — handlers iterate the model with items()");
    }
    if (this._variants.length > 1) {
      throw new TypeError(
        "kaya: a sum collection's template is its case arms — use kaya.forEach(c, (cases) => ...) and one cases.case(Ctor, (el) => ...) per constructor",
      );
    }
    return new ForTrace(this as Collection<unknown, unknown>) as unknown as Iterator<R>;
  }

  /** The ordinary For loop with its options: `for (const item of
   * items.rows({grow: 1, align: "stretch"}))`. */
  rows(opts: RowsOptions = {}): Rows<R> {
    const trace = this[Symbol.iterator]() as unknown as ForTrace;
    trace._grow = opts.grow ?? null;
    trace._align = opts.align ?? null;
    trace._a11yId = opts.a11yId ?? null;
    trace._reorderable = opts.reorderable ?? false;
    trace._onDrop = opts.onDrop ?? null;
    return {
      [Symbol.iterator]: () => trace as unknown as Iterator<R>,
      get container(): Widget {
        return trace._container();
      },
    };
  }

  /** The column header bar on this collection's For — the table spelling
   * of the same loop. The row template's body must hold a row of exactly
   * one cell per column; `onSort` takes the 0-based column index of a
   * header click, a nested template's copy keys first. Re-declare with
   * setColumns() after sorting. */
  columns(titles: readonly string[], opts: ColumnsOptions = {}): Iterable<R> {
    return new ColumnsTrace(this as Collection<unknown, unknown>, [...titles], opts) as unknown as Iterable<R>;
  }

  /** @internal Rebuild a model value from an undo delta's wire record. An
   * entry the mirror still holds is UPDATED IN PLACE. */
  _decode(variant: number, fields: (wire.Decoded | Uint8Array)[], current: unknown): E {
    const spec = this._variants[variant]!;
    if (spec.ctor === null) return fields[0] as E;
    const target = (current instanceof spec.ctor ? current : Object.create(spec.ctor.prototype)) as Record<string, unknown>;
    spec.names.forEach((name, i) => {
      target[name] = spec.decoders[i]!(fields[i]!);
    });
    return target as E;
  }

  /** @internal The constructor a model value holds — the discriminant
   * every write witnesses. */
  _variantFor(value: unknown): [number, Variant] {
    const only = this._variants.length === 1 ? this._variants[0]! : null;
    if (only !== null) {
      if (only.ctor !== null && (typeof value !== "object" || value === null)) {
        throw new TypeError(`kaya: ${runtime.describe(value)} is not a ${only.ctor.name} record`);
      }
      return [0, only];
    }
    for (let i = 0; i < this._variants.length; i++) {
      const spec = this._variants[i]!;
      if (spec.ctor !== null && value instanceof spec.ctor) return [i, spec];
    }
    throw new TypeError(`kaya: ${runtime.describe(value)} is not a constructor of this collection's union — build entries with the record types it declares`);
  }

  /** The instance of this (template-declared) collection inside the copy
   * selected by `path` — one key per enclosing For. */
  at(...path: Key[]): BoundCollection<E, R> {
    return new BoundCollection(this, path);
  }

  /** @internal */
  _purge(prefix: Key[]): void {
    journalInstances(this as Collection<unknown, unknown>);
    const head = JSON.stringify(prefix).slice(0, -1);
    for (const path of [...this._instances.keys()]) {
      if (path === JSON.stringify(prefix) || path.startsWith(head + ",")) this._instances.delete(path);
    }
    for (const child of this._children) child._purge(prefix);
  }
}

// ------------------------------------------------------------- scopes

class Container {
  readonly handle: Widget;

  constructor(handle: Widget) {
    this.handle = handle;
  }

  run<T>(body: ((container: Widget) => T) | undefined): T {
    _parents.push(this.handle.id);
    let out: T;
    try {
      out = body !== undefined ? body(this.handle) : (undefined as T);
    } finally {
      _parents.pop();
    }
    const atLiveTop = _tplDepth === 0 && (_parents.length === 0 || _parents[_parents.length - 1] === null);
    if (atLiveTop && _parents.length === 0) _pendingRoot = this.handle;
    return out;
  }
}

class Template {
  private readonly _opener: (id: number, target: number) => Uint8Array;
  private readonly _targetId: number;
  private readonly _isFor: boolean;
  private readonly _coll: Collection<unknown, unknown> | null;
  private _parent: number | null | undefined;
  handle!: Widget;

  constructor(opener: (id: number, target: number) => Uint8Array, targetId: number, isFor: boolean, coll: Collection<unknown, unknown> | null = null) {
    this._opener = opener;
    this._targetId = targetId;
    this._isFor = isFor;
    this._coll = coll;
  }

  enter(): unknown {
    this.handle = allocWidgetOrNode();
    // The container parents into the enclosing scope, but the record
    // must land after template_end: an add_child inside the blueprint
    // would cross zones.
    this._parent = _parents.length > 0 ? _parents[_parents.length - 1] : null;
    records().push(this._opener(this.handle.id, this._targetId));
    _tplDepth += 1;
    _parents.push(null); // template bodies root themselves
    if (this._isFor && this._coll !== null) {
      _forStack.push(_forStack.length);
      _forCollections.push(this._coll);
      const forIndex = _forStack[_forStack.length - 1]!;
      if (this._coll._variants.length > 1) return new Cases(forIndex, this._coll);
      return rowTracer(forIndex, this._coll, this._coll._variants[0]!);
    }
    return null;
  }

  exit(): void {
    if (this._isFor) {
      _forStack.pop();
      _forCollections.pop();
    }
    _parents.pop();
    _tplDepth -= 1;
    records().push(wire.tx_template_end());
    if (this._parent !== null && this._parent !== undefined) records().push(wire.tx_add_child(this._parent, this.handle.id));
  }
}

/** The for-of tracer: opens the For template and closes it when the loop
 * asks for a second element. THE BODY RUNS ONCE — stamping is the core's
 * replay. A break leaves the template open, caught at transaction exit. */
class ForTrace implements Iterator<unknown> {
  readonly _template: Template;
  _grow: number | null = null;
  _align: AlignValue | AlignName | null = null;
  _a11yId: Bindable | string | null = null;
  _reorderable = false;
  _onDrop: Handler | null = null;
  private _state = 0;

  constructor(coll: Collection<unknown, unknown>) {
    this._template = new Template(wire.tx_create_for, coll._id, true, coll);
  }

  next(): IteratorResult<unknown> {
    if (this._state === 0) {
      this._state = 1;
      const element = this._template.enter();
      _openTraces.push(this);
      return { value: element, done: false };
    }
    if (this._state === 1) {
      this._state = 2;
      // Traces close innermost-first; anything else means the loop
      // bodies interleaved template scopes.
      if (_openTraces.length === 0 || _openTraces[_openTraces.length - 1] !== this) {
        throw new Error("kaya: nested for-loops over collections must close innermost-first");
      }
      _openTraces.pop();
      this._template.exit();
      const handle = this._template.handle;
      if (this._grow !== null) records().push(wire.tx_set_grow(handle.id, Number(this._grow)));
      if (this._align !== null) records().push(wire.tx_set_align(handle.id, alignValue(this._align)));
      if (this._a11yId !== null) handle.a11yId(this._a11yId);
      if (this._reorderable) records().push(wire.tx_set_reorderable(handle.id, 1));
      if (this._onDrop !== null) handle.onDrop(this._onDrop);
    }
    return { value: undefined, done: true };
  }

  return(): IteratorResult<unknown> {
    // A break: the template stays open on the record, and the
    // transaction exit refuses it by name.
    return { value: undefined, done: true };
  }

  /** The For's own container, `rows().container` (docs/scroll-to-plan.md S1). */
  _container(): Widget {
    const handle = this._template.handle as Widget | undefined;
    if (handle === undefined) {
      throw new Error("kaya: rows().container before the loop declared the For — `for (const x of rows) {...}` names the container, then rows.container addresses it");
    }
    return handle;
  }
}

/** columns()'s wrapper over the for-of tracer: when the template closes,
 * emit the header declaration (the core validates the row template
 * against the declared arity, so it must follow the bodies), register
 * the sort handler, and remember the For handle for setColumns(). */
class ColumnsTrace implements Iterable<unknown> {
  private readonly _coll: Collection<unknown, unknown>;
  private readonly _titles: string[];
  private readonly _opts: ColumnsOptions;

  constructor(coll: Collection<unknown, unknown>, titles: string[], opts: ColumnsOptions) {
    this._coll = coll;
    this._titles = titles;
    this._opts = opts;
  }

  [Symbol.iterator](): Iterator<unknown> {
    const trace = this._coll[Symbol.iterator]() as unknown as ForTrace;
    const finish = (): void => {
      const handle = trace._template.handle;
      this._coll._forHandle = handle.id;
      const sort = this._opts.sort ?? Sort.NONE;
      records().push(wire.tx_set_column_headers(handle.id, sort.sorted, sort.direction, this._titles.length, 0, this._titles));
      if (this._opts.onSort !== undefined) app()._register(handle, wire.OCC_SORT_REQUESTED, this._opts.onSort);
      if (this._opts.grow !== undefined) records().push(wire.tx_set_grow(handle.id, Number(this._opts.grow)));
      if (this._opts.a11yId !== undefined) handle.a11yId(this._opts.a11yId);
    };
    return {
      next: () => {
        const result = trace.next();
        if (result.done) finish();
        return result;
      },
      return: () => trace.return(),
    };
  }
}

function allocWidgetOrNode(): Widget {
  // A declaration never rides the implicit transaction: with no scope and
  // no container it would be an orphan the core refuses at apply.
  if (_tx === null || (_implicit && !_recording && _parents.length === 0)) {
    throw new Error(
      "kaya: a widget is declared inside a scene scope — app.window(opts, () => ...), " +
        "pushEntry or addSection — or inside a container's body; here it would have no parent",
    );
  }
  // One counter for both (DESIGN.md, Binding conventions).
  return new Widget(app()._next("widget"), _tplDepth > 0);
}

function widget(kind: number): Widget {
  const handle = allocWidgetOrNode();
  records().push(wire.tx_create_widget(handle.id, kind));
  autoParent(handle.id);
  return handle;
}

function app(): App {
  if (runtime.CAPTURE_WORKER_OF !== null) requireAppThread();
  if (_app === null) throw new Error("kaya: no App — create one first: const app = new kaya.App()");
  return _app;
}

// -------------------------------------------------------------- windows

/** Create an auxiliary window (capability-gated: a phone host rejects it
 * at the root). Materializes hidden; mounting presents. The declarative
 * spelling is `app.createWindow(id, opts, body)`. */
export function showWindow(windowId: number): void {
  records().push(wire.tx_create_window(windowId));
}

/** Close and forget an auxiliary window — also the veto grammar's
 * confirmation after onCloseRequested. */
export function destroyWindow(windowId: number): void {
  records().push(wire.tx_destroy_window(windowId));
}

/** Pop the window's top navigation entry and forget its tree — also the
 * back-veto grammar's confirmation after onBack. */
export function popEntry(window = 0): void {
  records().push(wire.tx_pop_entry(window));
}

/** Dismiss a live sheet and forget its tree, child sheets with it — also
 * the dismiss-veto grammar's confirmation after onDismissRequested. */
export function dismissSheet(sheetId: number): void {
  records().push(wire.tx_dismiss_sheet(sheetId));
}

/** Select a section programmatically: configuration, never echoes
 * onSelected (the echo doctrine). */
export function selectSection(sectionId: number, window = 0): void {
  records().push(wire.tx_select_section(window, sectionId));
}

/** Make a document the active one (docs/doctabs-plan.md §2):
 * configuration, never echoes onSelected. */
export function selectDocument(documentId: number): void {
  records().push(wire.tx_select_document(documentId));
}

/** Close a document and forget its tree — also the close-veto grammar's
 * confirmation after onCloseRequested. Never echoes onClosed. A window
 * left with no documents closes. */
export function closeDocument(documentId: number): void {
  records().push(wire.tx_close_document(documentId));
}

/** A document's properties (docs/doctabs-plan.md §2.2). */
export type DocumentPropName = "title" | "tooltip" | "dirty" | "interceptClose";

/** A document property after its addDocument: a constant or a Signal. */
export function setDocumentProp(documentId: number, prop: DocumentPropName, value: string | boolean | Signal<string> | Signal<boolean>): void {
  records().push(documentPropRecord(documentId, prop, value));
}

function documentPropRecord(document: number, prop: DocumentPropName, value: unknown): Uint8Array {
  const text = prop === "title" || prop === "tooltip";
  if (value instanceof Signal) {
    const bind = { title: wire.tx_bind_document_title, tooltip: wire.tx_bind_document_tooltip, dirty: wire.tx_bind_document_dirty, interceptClose: wire.tx_bind_document_intercept_close }[prop];
    if (bind === undefined) throw new TypeError(`kaya: ${String(prop)} is not a document prop — the vocabulary is title, tooltip, dirty, interceptClose`);
    return bind(document, value.id);
  }
  if (text) {
    if (typeof value !== "string") throw new TypeError(`kaya: a document's ${prop} is a string or a Signal, got ${typeof value}`);
    return prop === "title" ? wire.tx_set_document_title(document, value) : wire.tx_set_document_tooltip(document, value);
  }
  if (typeof value !== "boolean") throw new TypeError(`kaya: a document's ${String(prop)} is a boolean or a Signal, got ${typeof value}`);
  if (prop === "dirty") return wire.tx_set_document_dirty(document, value);
  if (prop === "interceptClose") return wire.tx_set_document_intercept_close(document, value);
  throw new TypeError(`kaya: ${String(prop)} is not a document prop — the vocabulary is title, tooltip, dirty, interceptClose`);
}

/** An alert's three outcomes: the action the user pressed, by its slot,
 * or the cancel every native dismissal answers. */
export type AlertChoice = "action0" | "action1" | "cancel";

const ALERT_CHOICES: ReadonlyMap<number, AlertChoice> = new Map([
  [wire.ALERT_CHOICE_ACTION0, "action0"],
  [wire.ALERT_CHOICE_ACTION1, "action1"],
  [wire.ALERT_CHOICE_CANCEL, "cancel"],
] as const);

function alertChoice(code: number): AlertChoice {
  const name = ALERT_CHOICES.get(code);
  if (name === undefined) throw new Error(`kaya: an alert result carries choice ${code}, which this build does not know`);
  return name;
}

/** A notification's outcomes (docs/tasks-s3-plan.md N1): opened, refused,
 * or a reply from its field carrying the text the user sent
 * (docs/notification-reply-plan.md). Dismissal is not one of them: two
 * platforms never report it. */
export type NotificationOutcome = "activated" | "refused" | { readonly replied: string };

const NOTIFICATION_OUTCOMES: ReadonlyMap<number, NotificationOutcome> = new Map([
  [wire.NOTIFICATION_OUTCOME_ACTIVATED, "activated"],
  [wire.NOTIFICATION_OUTCOME_REFUSED, "refused"],
] as const);

function notificationOutcome(code: number): NotificationOutcome {
  const name = NOTIFICATION_OUTCOMES.get(code);
  if (name === undefined) throw new Error(`kaya: a notification result carries outcome ${code}, which this build does not know`);
  return name;
}

export type AlertOptions = {
  title?: string;
  message?: string;
  actions?: readonly string[];
  cancel: string;
  onResult?: (choice: AlertChoice) => void;
  window?: number;
};

/** Request a modal alert: up to two action labels (the platform floor)
 * plus the REQUIRED cancel label. onResult(choice) fires exactly once —
 * "action0" or "action1" for the actions, "cancel" for every native
 * dismissal — and WITHOUT it the call answers a promise of the choice
 * instead, whose continuation is its own implicit transaction. One alert
 * may be live per process. */
export function showAlert(opts: AlertOptions & { onResult: (choice: AlertChoice) => void }): number;
export function showAlert(opts: AlertOptions): Promise<AlertChoice>;
export function showAlert(opts: AlertOptions): number | Promise<AlertChoice> {
  const actions = [...(opts.actions ?? [])];
  if (actions.length > 2) throw new RangeError("an alert carries at most 2 actions (the platform floor)");
  if (!opts.cancel) throw new Error("the cancel slot always exists and needs a name — pass cancel:");
  const a = app();
  if (a._alertHandlers.size !== 0) throw new Error("kaya: an alert is already live");
  const alertId = a._next("alert");
  const record = wire.tx_show_alert(opts.window ?? 0, alertId, actions.length, opts.title ?? "", opts.message ?? "", actions[0] ?? "", actions[1] ?? "", opts.cancel);
  const show = (): void => {
    records().push(record);
  };
  if (opts.onResult !== undefined) {
    registerDialog(a._alertHandlers, alertId, opts.onResult);
    show();
    return alertId;
  }
  return new Promise<AlertChoice>((resolve) => {
    registerDialog(a._alertHandlers, alertId, resolve);
    show();
  });
}

/** docs/toast-plan.md T5. */
export type ToastOutcome = "action" | "closed";

const TOAST_OUTCOMES: ReadonlyMap<number, ToastOutcome> = new Map([
  [wire.TOAST_OUTCOME_ACTION, "action"],
  [wire.TOAST_OUTCOME_CLOSED, "closed"],
]);

function toastOutcome(code: number): ToastOutcome {
  const name = TOAST_OUTCOMES.get(code);
  if (name === undefined) throw new Error(`kaya: a toast result carries outcome ${code}, which this build does not know`);
  return name;
}

/** docs/toast-plan.md T6. */
export type ToastDuration = "short" | "long";

const TOAST_DURATIONS: Readonly<Record<ToastDuration, number>> = {
  short: wire.TOAST_DURATION_SHORT,
  long: wire.TOAST_DURATION_LONG,
};

export type ToastOptions = {
  text: string;
  action?: string;
  /** docs/toast-plan.md T4: the transaction must be `undoable`. */
  undo?: boolean;
  duration?: ToastDuration;
  onResult?: (outcome: ToastOutcome) => void;
  window?: number;
};

/** docs/toast-plan.md; without onResult the call answers a promise, as
 * showAlert does. */
export function showToast(opts: ToastOptions & { onResult: (outcome: ToastOutcome) => void }): number;
export function showToast(opts: ToastOptions): Promise<ToastOutcome>;
export function showToast(opts: ToastOptions): number | Promise<ToastOutcome> {
  if (opts.undo === true && !opts.action) throw new Error("kaya: an undo toast's button needs a label — pass action:");
  const kind = opts.undo === true ? wire.TOAST_ACTION_UNDO : opts.action ? wire.TOAST_ACTION_APP : wire.TOAST_ACTION_NONE;
  const a = app();
  const toastId = a._next("alert");
  const record = wire.tx_show_toast(opts.window ?? 0, toastId, TOAST_DURATIONS[opts.duration ?? "short"], kind, opts.text, opts.action ?? "");
  if (opts.onResult !== undefined) {
    registerDialog(a._toastHandlers, toastId, opts.onResult);
    records().push(record);
    return toastId;
  }
  return new Promise<ToastOutcome>((resolve) => {
    registerDialog(a._toastHandlers, toastId, resolve);
    records().push(record);
  });
}

/** docs/toast-plan.md T5: no answer follows. */
export function dismissToast(toast: number): void {
  records().push(wire.tx_dismiss_toast(toast));
}

export type NotificationOptions = {
  /** The GUEST's id: many notifications may be live at once, and an id
   * retires on its result or its cancel. */
  notification: number;
  title: string;
  body?: string;
  /** A UNIX time in seconds, handed to the OS scheduler where one
   * exists. Absent (0) posts now. */
  at?: number;
  /** A text field on the notification with this placeholder, where the
   * platform draws one (`capabilities().notificationReply`): what the user
   * sends answers `{ replied: text }` (docs/notification-reply-plan.md). */
  reply?: string;
  onResult?: (outcome: NotificationOutcome) => void;
};

/** Post a local notification (docs/tasks-s3-plan.md N1, N2): the alert's
 * grammar without a window — the platform shows it outside the app.
 * onResult(outcome) fires exactly once, "activated" when the user opened
 * it and "refused" when the platform would not post it, and WITHOUT it
 * the call answers a promise of the outcome instead, whose continuation
 * is its own implicit transaction (docs/js-plan.md §4, showAlert's own
 * twin). */
export function showNotification(opts: NotificationOptions & { onResult: (outcome: NotificationOutcome) => void }): number;
export function showNotification(opts: NotificationOptions): Promise<NotificationOutcome>;
export function showNotification(opts: NotificationOptions): number | Promise<NotificationOutcome> {
  if (!opts.title) throw new Error("a notification needs a title — pass title:");
  const a = app();
  const id = opts.notification;
  const show = (): void => {
    records().push(wire.tx_show_notification(id, opts.at ?? 0, opts.title, opts.body ?? "", opts.reply ?? ""));
  };
  if (opts.onResult !== undefined) {
    a._notificationHandlers.set(id, opts.onResult);
    show();
    return id;
  }
  return new Promise<NotificationOutcome>((resolve) => {
    a._notificationHandlers.set(id, resolve);
    show();
  });
}

/** Withdraw a pending or delivered notification (a reminder that was
 * cleared). No answer follows; an unknown id is ignored. */
export function cancelNotification(notification: number): void {
  records().push(wire.tx_cancel_notification(notification));
}

/** Ask the platform to show `count` on the app's icon, 0 clearing it
 * (docs/app-badge-plan.md). Never refused: `capabilities().badge` says
 * whether a number will appear. */
export function setBadge(count: number): void {
  records().push(wire.tx_set_badge(count));
}

/** Register the PROCESS-LEVEL notification handler
 * (docs/tasks-s9-plan.md R1): f(notification, outcome) receives every
 * result whose id has no one-shot handler bound at the show — which is
 * the whole of a process the platform RELAUNCHED for a tap, since it
 * never called showNotification. NO PROMISE TWIN, unlike showAlert and
 * showNotification: a promise settles once and this handler explicitly
 * does not retire, so the twin would be a different semantics wearing
 * the family's spelling. It needs no transaction; call it beside the
 * scene declaration. */
export function onNotificationActivation(f: (notification: number, outcome: NotificationOutcome) => void): void {
  app()._notificationActivation = f;
}

/** Register the PROCESS-LEVEL leftover-backup handler
 * (docs/rich-document-plan.md RD15 B): f(backup) receives each backup a
 * safe save left that this launch could not prove redundant, and answers
 * backup.restore() or backup.discard() (both block), or nothing, which
 * keeps it for the next launch. Register it before the first build.
 * ANDROID ONLY: a rename cannot leave a backup, so on iOS and the desktops
 * it never fires. */
export function onBackupLeft(f: (backup: LeftoverBackup) => void): void {
  app()._backupLeft = f;
}

/** Declare a link ROUTE and the handler that answers it
 * (docs/app-links-plan.md §4): `kaya.link("task/{key}", f)` matches
 * `<scheme>://task/t1` and calls `f({ key: "t1" })`. Segments split on
 * `/`, `{name}` captures one segment, a literal segment matches itself;
 * the query's pairs join the params and a capture wins a name clash.
 * The params are a PLAIN OBJECT, the shape JS already reads a query
 * string into, rather than a Map.
 *
 * PROCESS-LEVEL, onNotificationActivation's shape: it does not retire
 * and it needs no transaction — declared before the first one the record
 * waits and rides the head of it, declared inside a handler it rides
 * that handler's, and it never opens the implicit one. A URL that
 * arrives before the app thread exists is delivered first, and one no
 * route matched is announced by the core and reaches nothing here.
 *
 * NOTHING HERE READS THE PATTERN. The core is the one parser and the one
 * author of every refusal — an empty pattern, an empty segment, a
 * malformed one, a duplicate — and it faults at apply with the whole
 * sentence, where every other declaration refusal in kaya lands
 * (tools/check-sugar-surface.py refuses a reason spelled here). */
export function link(pattern: string, f: (params: Record<string, string>) => void): void {
  if (typeof pattern !== "string") throw new Error("kaya: link() takes a route pattern as a string (\"task/{key}\")");
  const a = app();
  const route = a._next("link_route");
  a._linkHandlers.set(route, f);
  a._pendingRecords.push(wire.tx_declare_link_route(route, pattern));
}

// ---------------------------------------------------------------- files

/** One picked file: a handle to redeem, a display name, and `localPath`
 * — a RE-OPENABLE NAME, empty unless re-opening it actually works (the
 * three desktops, neither phone). */
export class PickedFile {
  readonly handle: number;
  readonly name: string;
  /** A RE-OPENABLE NAME, null unless re-opening it actually works. */
  readonly localPath: string | null;

  /** @internal */
  constructor(handle: number, name: string, localPath: string) {
    this.handle = handle;
    this.name = name;
    this.localPath = localPath === "" ? null : localPath;
  }

  /** The whole file's bytes, read by the addon over the platform handle —
   * the one spelling that works on all three desktops (Windows hands back
   * a HANDLE that node's own C runtime cannot adopt; docs/js-plan.md §6).
   * BLOCKS, possibly for a long time. */
  read(): Uint8Array {
    return runtime.readPicked(this.handle);
  }

  /** A durable reference to this file (docs/restoration-plan.md SR11),
   * redeemed at a later launch by `redeem`; throws KayaReferenceError. */
  reference(): string {
    const [code, text] = runtime.referenceMint(this.handle);
    if (code !== 0) throw new KayaReferenceError(code, text);
    return text;
  }

  /** Replace the file's content — what a save dialog's answer opens as
   * (docs/save-plan.md D1). A string is written as UTF-8. BLOCKS. */
  write(bytes: Uint8Array | string): void {
    runtime.writePicked(this.handle, typeof bytes === "string" ? new TextEncoder().encode(bytes) : bytes);
  }

  /** THE SAFE SAVE (docs/rich-document-plan.md §4.1): on return the
   * document holds exactly these bytes; if this throws it holds its old
   * contents. A string is written as UTF-8. BLOCKS, like read() and
   * write(). On Android only, a crash inside the save can leave a backup
   * that the next launch hands to onBackupLeft; a rename cannot leave one,
   * so on iOS and the desktops that never fires. */
  save(bytes: Uint8Array | string): void {
    runtime.savePicked(this.handle, typeof bytes === "string" ? new TextEncoder().encode(bytes) : bytes);
  }

  /** The streaming route: `{fd, seekable}` — a descriptor for node:fs, and
   * whether it supports random access. Unix only (see read/write); close
   * it with fs.closeSync. BLOCKS. */
  open(mode: FileMode = "read"): { fd: number; seekable: boolean } {
    return runtime.openPicked(this.handle, fileMode(mode));
  }
}

/** A backup a safe save left that this launch could not prove redundant
 * (docs/rich-document-plan.md §4.1, RD15 B), handed to onBackupLeft before
 * anything else. `backupFile` is the backup, readable and never writable;
 * `document` the document when it still opens, else null; `measured` what
 * kaya read. ANDROID ONLY: a rename cannot leave a backup, so on iOS and the
 * desktops this never arrives. Unanswered, it comes back at the next
 * launch. */
export class LeftoverBackup {
  readonly backup: number;
  readonly name: string;
  readonly backupFile: PickedFile;
  readonly document: PickedFile | null;
  readonly measured: string;

  /** @internal */
  constructor(backup: number, name: string, backupFile: PickedFile, document: PickedFile | null, measured: string) {
    this.backup = backup;
    this.name = name;
    this.backupFile = backupFile;
    this.document = document;
    this.measured = measured;
  }

  /** Write the backup back over the document through the safe save, then
   * delete it. BLOCKS. */
  restore(): void {
    runtime.answerBackup(this.backup, wire.BACKUP_ANSWER_RESTORE);
  }

  /** Delete the backup and keep the document as it is. */
  discard(): void {
    runtime.answerBackup(this.backup, wire.BACKUP_ANSWER_DISCARD);
  }
}

/** How a picked file is re-opened (crates/kaya/src/spec.rs decides the
 * numbers; tools/check-file-modes.py holds them together). */
export type FileMode = "read" | "write" | "read_write";

const FILE_MODES: Record<FileMode, number> = {
  read: wire.FILE_MODE_READ,
  write: wire.FILE_MODE_WRITE,
  read_write: wire.FILE_MODE_READ_WRITE,
};

function fileMode(mode: unknown): number {
  return vocab(FILE_MODES, "mode", mode, '"read"');
}

export type Filter = readonly [label: string, extensions: string | readonly string[]];

/** What an open dialog offers (docs/photo-attach-plan.md §1): "images" opens
 * the photo library's own picker on the phones and filters to images on the
 * desktops. */
export type FileContent = "any" | "images";

/** A context action's swipe on its row (docs/swipe-actions-plan.md §1). */
export type Swipe = "leading" | "trailing" | "leading_full" | "trailing_full";

const SWIPES: Record<Swipe, number> = {
  leading: wire.SWIPE_LEADING,
  trailing: wire.SWIPE_TRAILING,
  leading_full: wire.SWIPE_LEADING_FULL,
  trailing_full: wire.SWIPE_TRAILING_FULL,
};

const FILE_CONTENTS: Record<FileContent, number> = {
  any: wire.FILE_CONTENT_ANY,
  images: wire.FILE_CONTENT_IMAGES,
};

function boundValue(what: string, points: unknown): number {
  if (typeof points !== "number" || !Number.isFinite(points) || points <= 0) {
    throw new TypeError(`kaya: ${what} is a bound in points, a positive number, not ${runtime.describe(points)}`);
  }
  return points;
}

export type PickOptions = { filters?: readonly Filter[]; onResult?: (files: PickedFile[]) => void; window?: number; content?: FileContent };

/** Ask the platform for files. THE PICK, NOT THE OPEN. Cancel is the
 * empty list; one dialog may be live per process. */
export function pickFiles(opts: PickOptions & { onResult: (files: PickedFile[]) => void }): number;
export function pickFiles(opts?: PickOptions): Promise<PickedFile[]>;
export function pickFiles(opts: PickOptions = {}): number | Promise<PickedFile[]> {
  return pick(true, opts);
}

export type PickOneOptions = { filters?: readonly Filter[]; onResult?: (file: PickedFile | null) => void; window?: number; content?: FileContent };

/** The single-file spelling: the handler (or the promise) receives zero
 * or one file. Cancel is null, saveFile's own shape. */
export function pickFile(opts: PickOneOptions & { onResult: (file: PickedFile | null) => void }): number;
export function pickFile(opts?: PickOneOptions): Promise<PickedFile | null>;
export function pickFile(opts: PickOneOptions = {}): number | Promise<PickedFile | null> {
  const { onResult, ...rest } = opts;
  if (onResult === undefined) {
    return (pick(false, rest) as Promise<PickedFile[]>).then((files) => files[0] ?? null);
  }
  return pick(false, { ...rest, onResult: (files) => onResult(files[0] ?? null) }) as number;
}

export type SaveOptions = { filters?: readonly Filter[]; onResult?: (file: PickedFile | null) => void; window?: number };

/** Ask the platform WHERE TO SAVE. `suggestedName` is the name the
 * dialog opens with; READ THE NAME YOU GOT. Cancel is null. What you get
 * back opens empty (docs/save-plan.md D1). */
export function saveFile(suggestedName: string, opts: SaveOptions & { onResult: (file: PickedFile | null) => void }): number;
export function saveFile(suggestedName: string, opts?: SaveOptions): Promise<PickedFile | null>;
export function saveFile(suggestedName: string, opts: SaveOptions = {}): number | Promise<PickedFile | null> {
  const a = app();
  if (a._fileDialogHandlers.size !== 0 || a._fontDialogHandlers.size !== 0) throw new Error("kaya: a file dialog is already live");
  const dialogId = a._next("file_dialog");
  const onResult = opts.onResult;
  const record = wire.tx_show_save_dialog(opts.window ?? 0, dialogId, String(suggestedName), filters(opts.filters ?? []));
  const show = (): void => {
    records().push(record);
  };
  if (onResult === undefined) {
    return new Promise<PickedFile | null>((resolve) => {
      registerDialog(a._fileDialogHandlers, dialogId, (files) => resolve(files[0] ?? null));
      show();
    });
  }
  registerDialog(a._fileDialogHandlers, dialogId, (files) => onResult(files[0] ?? null));
  show();
  return dialogId;
}

/** One face of a family: the OpenType weight class (1 to 1000), the slope,
 * the width class (1 to 9, 5 normal), and the platform's name for it, for
 * showing only (docs/font-picker-plan.md §2.2). */
export type FontFace = { readonly weight: number; readonly italic: boolean; readonly width: number; readonly name: string };

/** A family and one of its faces: the font picker's answer. */
export type FontChoice = { readonly family: string; readonly weight: number; readonly italic: boolean; readonly width: number };

export type FontOptions = {
  codeOnly?: boolean;
  faces?: boolean;
  initial?: FontChoice;
  onResult?: (choice: FontChoice | null) => void;
  window?: number;
};

/** Ask the platform's font picker for a family and, with `faces`, a face,
 * among monospaced families only with `codeOnly` (docs/font-picker-plan.md
 * §4). Out of the file dialogs' one live slot; cancel is null and nothing
 * is applied by kaya. */
export function chooseFont(opts: FontOptions & { onResult: (choice: FontChoice | null) => void }): number;
export function chooseFont(opts?: FontOptions): Promise<FontChoice | null>;
export function chooseFont(opts: FontOptions = {}): number | Promise<FontChoice | null> {
  const a = app();
  if (a._fileDialogHandlers.size !== 0 || a._fontDialogHandlers.size !== 0) {
    throw new Error("kaya: a file dialog is already live");
  }
  const dialogId = a._next("file_dialog");
  const initial = opts.initial;
  const record = wire.tx_show_font_dialog(
    opts.window ?? 0, dialogId, opts.codeOnly ? 1 : 0, opts.faces ? 1 : 0,
    initial?.weight ?? 0, initial?.italic ? 1 : 0, initial?.width ?? 0, initial?.family ?? "");
  const onResult = opts.onResult;
  if (onResult === undefined) {
    return new Promise<FontChoice | null>((resolve) => {
      registerDialog(a._fontDialogHandlers, dialogId, resolve);
      records().push(record);
    });
  }
  registerDialog(a._fontDialogHandlers, dialogId, onResult);
  records().push(record);
  return dialogId;
}

/** The advisory filter encoding BOTH dialogs share: alternating label
 * and space-separated extensions. */
function filters(list: readonly Filter[]): string[] {
  const flat: string[] = [];
  for (const [label, exts] of list) {
    flat.push(String(label));
    flat.push(typeof exts === "string" ? exts : exts.join(" "));
  }
  return flat;
}

function registerDialog<T>(handlers: Map<number, T>, id: number, handler: T): void {
  records();
  journalOnce({}, () => { handlers.delete(id); });
  handlers.set(id, handler);
}

function pick(multiple: boolean, opts: PickOptions): number | Promise<PickedFile[]> {
  const a = app();
  if (a._fileDialogHandlers.size !== 0 || a._fontDialogHandlers.size !== 0) throw new Error("kaya: a file dialog is already live");
  const dialogId = a._next("file_dialog");
  const content = vocab(FILE_CONTENTS, "content", opts.content ?? "any", '"images"');
  const record = wire.tx_show_file_dialog(opts.window ?? 0, dialogId, multiple ? 1 : 0, content, filters(opts.filters ?? []));
  const show = (): void => {
    records().push(record);
  };
  if (opts.onResult !== undefined) {
    registerDialog(a._fileDialogHandlers, dialogId, opts.onResult);
    show();
    return dialogId;
  }
  return new Promise<PickedFile[]>((resolve) => {
    registerDialog(a._fileDialogHandlers, dialogId, resolve);
    show();
  });
}

// ------------------------------------------------------------ clipboard

/** One representation, arriving — the sum `copy` is the record of:
 * `if (clip instanceof kaya.Representation.Text) ...`. */
class RepText {
  readonly text: string;
  constructor(text: string) {
    this.text = text;
  }
}
class RepHtml {
  readonly html: string;
  constructor(html: string) {
    this.html = html;
  }
}
/** Encoded image bytes. What comes back may be a re-encode. */
class RepImage {
  readonly bytes: Uint8Array;
  constructor(bytes: Uint8Array) {
    this.bytes = bytes;
  }
}
/** PickedFile, plural INSIDE one representation. */
class RepFiles {
  readonly files: PickedFile[];
  constructor(files: PickedFile[]) {
    this.files = files;
  }
}
/** An app-defined format, round-tripped verbatim. */
class RepCustom {
  readonly id: string;
  readonly bytes: Uint8Array;
  constructor(id: string, bytes: Uint8Array) {
    this.id = id;
    this.bytes = bytes;
  }
}
export const Representation = Object.freeze({ Text: RepText, Html: RepHtml, Image: RepImage, Files: RepFiles, Custom: RepCustom });
export type Clip = RepText | RepHtml | RepImage | RepFiles | RepCustom;

/** Turn the decoder's {clip, values} into the sum, or null — EMPTY IS THE
 * UNIVERSAL NO, and the platforms do not say which. */
function representation(payload: wire.ClipPayload): Clip | null {
  const { clip, values } = payload;
  if (clip === wire.CLIP_TEXT) return new Representation.Text(values[0] as string);
  if (clip === wire.CLIP_HTML) return new Representation.Html(values[0] as string);
  if (clip === wire.CLIP_IMAGE) return new Representation.Image(values[0] as Uint8Array);
  if (clip === wire.CLIP_CUSTOM) return new Representation.Custom(values[0] as string, values[1] as Uint8Array);
  if (clip === wire.CLIP_FILES) {
    const files: PickedFile[] = [];
    for (let i = 0; i + 2 < values.length; i += 3) {
      files.push(new PickedFile(values[i] as number, values[i + 1] as string, values[i + 2] as string));
    }
    return new Representation.Files(files);
  }
  return null;
}

/** What a drop delivered (docs/dnd-plan.md D1): `clip` is the sum a paste
 * already delivers, `operation` is OP_COPY, OP_MOVE or null, `point` is
 * (x, y) in the destination's own coordinates, and `anchor`/`before` are
 * the reorder's landing row and side (D8). */
export type Dropped = {
  point: [number, number];
  operation: string | null;
  anchor: wire.Decoded[];
  before: boolean;
  clip: Clip | null;
};

/** The drag_op word, or null for a cancelled or refused drag. */
function operation(mask: number): string | null {
  if (mask === wire.DRAG_OP_COPY) return OP_COPY;
  if (mask === wire.DRAG_OP_MOVE) return OP_MOVE;
  return null;
}

/** The drag_op mask a guest's words name; empty withdraws. */
function operationMask(operations: readonly string[]): number {
  let mask = 0;
  for (const op of operations) {
    if (op === OP_COPY) mask |= wire.DRAG_OP_COPY;
    else if (op === OP_MOVE) mask |= wire.DRAG_OP_MOVE;
    else {
      throw new Error(
        `kaya: ${JSON.stringify(op)} is not a drag operation — copy and move are the vocabulary, and link and ask are refused (docs/dnd-plan.md D3)`,
      );
    }
  }
  return mask;
}

/** A keyed declaration names ONE STAMPED COPY, so it takes a template
 * node — a live widget is one thing on screen and has no keys
 * (docs/dnd-plan.md §4). */
function templateZoneOnly(handle: Handle, what: string): void {
  if (!(handle instanceof Widget && handle.isNode)) {
    throw new Error(
      `kaya: ${what} names ONE STAMPED COPY — it takes a template node and that copy's keys, and a live widget is one thing on screen (docs/dnd-plan.md §4)`,
    );
  }
}

/** One drag representation's source (docs/dnd-plan.md §4): the row's own
 * field, packed as `level << 32 | field` for the slot it fills, or null
 * for a constant the caller writes itself. `draggable({ text: row.title })`
 * binds the way `label({ bind: row.title })` does, and every stamped copy
 * resolves it from its own record. */
function dragSlot(handle: Handle, keys: Key[], what: string, value: unknown): I64 | null {
  if (value instanceof Signal) {
    throw new TypeError(
      `kaya: a drag payload's ${what} cannot be a signal — a payload is app-updated state, re-declared when it changes (docs/dnd-plan.md D1), and inside a For's body it binds a constant or the row's own field (§4)`,
    );
  }
  let level: number;
  let field: number;
  if (value instanceof FieldRef) {
    level = value._level();
    field = value._index;
  } else if (value instanceof Element) {
    level = value._level();
    field = 0;
  } else if (value instanceof CaseElement) {
    throw new TypeError(
      `kaya: a drag payload's ${what} takes one of the row's fields (row.title), not a case element — inside a case arm project the field (docs/dnd-plan.md §4)`,
    );
  } else {
    return null;
  }
  if (keys.length > 0) {
    throw new Error(
      `kaya: draggableAt names ONE stamped copy, whose payload is already resolved — bind ${what} to the row's field in the For's body instead (docs/dnd-plan.md §4)`,
    );
  }
  if (!(handle instanceof Widget && handle.isNode)) {
    throw new Error(
      `kaya: a live widget's drag payload cannot bind ${what} to a row's field — a live widget is one thing on screen and has no row (docs/dnd-plan.md §4)`,
    );
  }
  return new I64(level * 2 ** 32 + field);
}

function dropped(payload: wire.DroppedPayload): Dropped {
  return {
    point: payload.point,
    operation: operation(payload.operation),
    anchor: payload.anchor,
    before: payload.before,
    clip: representation(payload.clip),
  };
}

/** What one undo step put back: the CORE-AUTHORITATIVE restored state
 * (docs/undo-plan.md D5). The collection mirrors are already reconciled
 * before your handler runs; signals and text are handed to the app.
 * NAMED FIELDS over the wire's positional tuples — `signal`/`collection`
 * are the resolved handles, not bare ids. */
export type UndoDelta = {
  /** A restored blob field (a Document's bytes, an image's) arrives
   * REDEEMED: the delta names it by occurrence handle and the decoder
   * takes the bytes (crates/kaya/src/wire.rs, `undo_body`). */
  signals: { signal: Signal<unknown> | null; signalId: number; value: wire.Decoded | Uint8Array }[];
  /** `widgetId` is the wire's own id, not a handle: this binding keeps no
   * widget registry to resolve it through. */
  texts: { widgetId: number; path: Key[]; text: string }[];
  entries: { collection: Collection<unknown, unknown> | null; collectionId: number; path: Key[]; key: Key; state: { variant: number; fields: (wire.Decoded | Uint8Array)[] } | null }[];
  orders: { collection: Collection<unknown, unknown> | null; collectionId: number; path: Key[]; keys: Key[] }[];
};

/** Resolve the wire's raw tuples into UndoDelta's named-field handles.
 * NOTHING IS DROPPED: a signal or collection id this process does not
 * hold answers a null handle beside its own id, so the app-visible
 * delta counts what the core sent — the count every other binding
 * hands over. The internal fold below is the one that skips. */
function undoDelta(app: App, payload: wire.UndoPayload): UndoDelta {
  const signals: UndoDelta["signals"] = payload.signals.map(([id, value]) => ({
    signal: app._signals.get(id) ?? null,
    signalId: id,
    value,
  }));
  const texts: UndoDelta["texts"] = payload.texts.map(([widgetId, path, text]) => ({ widgetId, path: path as Key[], text }));
  const entries: UndoDelta["entries"] = payload.entries.map(([collId, path, key, state]) => ({
    collection: app._collections.get(collId) ?? null,
    collectionId: collId,
    path: path as Key[],
    key: key as Key,
    state: state === null ? null : { variant: state[0], fields: state[1] },
  }));
  const orders: UndoDelta["orders"] = payload.orders.map(([collId, path, keys]) => ({
    collection: app._collections.get(collId) ?? null,
    collectionId: collId,
    path: path as Key[],
    keys: keys as Key[],
  }));
  return { signals, texts, entries, orders };
}

// ------------------------------------------------------------ rich text
// A `rich` textarea's document surface (docs/rich-text-plan.md R1): the
// app reads ONE Document this binding keeps current from the deltas.

/** One paragraph kind, carried as the `block` attribute's value
 * (docs/rich-text-plan.md R3): drawn by the backend, never stored, so the
 * bytes an app and a backend count are the same bytes. */
export const Block = Object.freeze({
  BODY: "body",
  HEADING1: "heading1",
  HEADING2: "heading2",
  HEADING3: "heading3",
  QUOTE: "quote",
  CODE_BLOCK: "code_block",
} as const);
export type BlockName = (typeof Block)[keyof typeof Block];
const BLOCK_NAMES: readonly string[] = Object.values(Block);

function blockValue(kind: unknown): BlockName {
  if (typeof kind !== "string") {
    throw new TypeError(`kaya: a block kind is one of ${JSON.stringify(BLOCK_NAMES)}, not ${runtime.describe(kind)} (docs/rich-text-plan.md R3)`);
  }
  if (!BLOCK_NAMES.includes(kind)) {
    throw new Error(`kaya: ${JSON.stringify(kind)} is not a block kind — one of ${JSON.stringify(BLOCK_NAMES)} (docs/rich-text-plan.md R3)`);
  }
  return kind as BlockName;
}

/** A list item's kind, the `list` attribute's value
 * (docs/rich-document-plan.md RD2); NONE is its absence, as BODY is a
 * block's. */
export const ListKind = Object.freeze({
  NONE: "none",
  BULLET: "bullet",
  NUMBERED: "numbered",
  CHECK: "check",
} as const);
export type ListKindName = (typeof ListKind)[keyof typeof ListKind];
const LIST_NAMES: readonly string[] = Object.values(ListKind);

/** A highlighter's colour, the `highlight` attribute's value
 * (docs/highlight-plan.md H1); NONE is its absence. */
export const HighlightColor = Object.freeze({
  NONE: "none",
  YELLOW: "yellow",
  ORANGE: "orange",
  PINK: "pink",
  PURPLE: "purple",
  BLUE: "blue",
  GREEN: "green",
} as const);
export type HighlightColorName = (typeof HighlightColor)[keyof typeof HighlightColor];
const HIGHLIGHT_NAMES: readonly string[] = Object.values(HighlightColor);

/** A paragraph's alignment, the `align` attribute's value; START is its
 * absence. */
export const ParagraphAlign = Object.freeze({
  START: "start",
  CENTER: "center",
  END: "end",
  JUSTIFY: "justify",
} as const);
export type ParagraphAlignName = (typeof ParagraphAlign)[keyof typeof ParagraphAlign];
const PARAGRAPH_ALIGN_NAMES: readonly string[] = Object.values(ParagraphAlign);

function oneOf<T extends string>(noun: string, names: readonly string[], kind: unknown): T {
  if (typeof kind !== "string" || !names.includes(kind)) {
    throw new Error(`kaya: ${typeof kind === "string" ? JSON.stringify(kind) : runtime.describe(kind)} is not a ${noun} — one of ${JSON.stringify(names)} (docs/rich-document-plan.md RD1)`);
  }
  return kind as T;
}

const PARAGRAPH_ATTRS: readonly string[] = ["block", "list", "indent", "checked", "start", "align"];

/** crates/kaya/src/richdoc.rs is_paragraph_attr (RD17 A). */
function isParagraphAttr(name: string): boolean {
  if (PARAGRAPH_ATTRS.includes(name)) return true;
  if (!name.startsWith("para:")) return false;
  const key = name.slice("para:".length);
  return key !== "" && key !== "spans" && !PARAGRAPH_ATTRS.includes(key);
}
const ABSENT_VALUES: ReadonlyMap<string, string> = new Map([
  ["block", "body"],
  ["list", "none"],
  ["indent", "0"],
  ["align", "start"],
]);

/** The core's one spelling of a value the fold takes before the core sees
 * it (crates/kaya/src/richdoc.rs, canonical_value). */
function canonicalValue(name: string, value: string): string {
  return name === "color" ? value.toUpperCase() : value;
}

/** A `.kdoc` file read (docs/rich-document-plan.md §4): the document, and
 * `readOnly` naming why it may only be read when it carries a name this
 * kaya cannot keep through an edit (RD8); null when editable. */
export type Kdoc = { readonly document: Document; readonly readOnly: string | null };

/** A half-open span in kaya's unit — UTF-8 BYTE offsets
 * (docs/ranges-units.md §7). The `[start, stop]` pair every write side
 * already takes, on the read side too: JS has no range type, and a
 * labelled readonly tuple is the pair with range semantics. */
export type Span = readonly [start: number, stop: number];

/** The wire's own spelling of a flag attribute; `markValue` coerces a
 * boolean to it and `Run.isFlag` reads it back. */
const FLAG = "true";

/** One attribute over one span. `value` is a URL for a link and a kind
 * for a block; a flag attribute ("bold", "italic", …) carries the wire's
 * own string and is read back as the boolean `isFlag`. */
export type Run = { readonly range: Span; readonly name: string; readonly value: string; readonly isFlag: boolean };

/** Every Run is minted here, so `isFlag` cannot drift from `value`. */
function makeRun(range: Span, name: string, value: string): Run {
  return { range, name, value, isFlag: value === FLAG };
}

/** One run, for an app that builds a Document's runs itself rather than
 * chaining `mark`: a flag attribute takes the boolean and everything else
 * its own string. */
export function run(range: Span, name: string, value: string | boolean): Run {
  return makeRun(textRange("run", range), String(name), markValue("a run's value", value));
}

/** The same run over another span — what a splice does. */
function reSpan(run: Run, range: Span): Run {
  return { ...run, range };
}

function shifted(span: Span, by: number): Span {
  return [span[0] + by, span[1] + by];
}

/** A toolbar act over a range; `value` null is the attribute taken off. */
export type Format = { readonly range: Span; readonly name: string; readonly value: string | null; readonly isFlag: boolean };

/** Where a `rich` textarea's selection is and the attributes that hold
 * over ALL of it, in name order (docs/phone-format-plan.md §3). */
export class Selection {
  readonly range: Span;
  readonly attrs: readonly Run[];

  constructor(range: Span, attrs: readonly Run[]) {
    this.range = range;
    this.attrs = attrs;
  }

  /** Whether `name` holds over the whole selection (at a caret: whether
   * the next typed character takes it). */
  has(name: string): boolean {
    return this.attrs.some((a) => a.name === name);
  }

  /** The paragraph kind every touched paragraph shares; Block.BODY for
   * body text and for paragraphs of different kinds. */
  block(): BlockName {
    const found = this.attrs.find((a) => a.name === "block" && BLOCK_NAMES.includes(a.value));
    return found === undefined ? Block.BODY : (found.value as BlockName);
  }

  /** The list kind every touched paragraph shares; ListKind.NONE
   * otherwise. */
  list(): ListKindName {
    const found = this.attrs.find((a) => a.name === "list" && LIST_NAMES.includes(a.value));
    return found === undefined ? ListKind.NONE : (found.value as ListKindName);
  }

  /** The alignment every touched paragraph shares; ParagraphAlign.START
   * otherwise. */
  paragraphAlign(): ParagraphAlignName {
    const found = this.attrs.find((a) => a.name === "align" && PARAGRAPH_ALIGN_NAMES.includes(a.value));
    return found === undefined ? ParagraphAlign.START : (found.value as ParagraphAlignName);
  }

  /** The colour holding over the whole selection, `#RRGGBB`, or null. */
  color(): string | null {
    return this.attrs.find((a) => a.name === "color")?.value ?? null;
  }

  /** The highlight holding over the whole selection; HighlightColor.NONE
   * otherwise. */
  highlight(): HighlightColorName {
    const found = this.attrs.find((a) => a.name === "highlight" && HIGHLIGHT_NAMES.includes(a.value));
    return found === undefined ? HighlightColor.NONE : (found.value as HighlightColorName);
  }
}

function selectionOf(tail: readonly wire.Decoded[]): Selection {
  if (tail.length < 2 || tail.length % 2 !== 0) {
    throw new Error(`kaya: a text_selected carries ${tail.length} values, want 2 plus two per attribute`);
  }
  const [start, stop] = tail;
  if (typeof start !== "number" || typeof stop !== "number") {
    throw new Error(`kaya: a text_selected's offsets are a ${runtime.describe(start)} and a ${runtime.describe(stop)}, want two integers`);
  }
  const range = decodedSpan("text_selected", start, stop);
  const attrs: Run[] = [];
  for (let at = 2; at < tail.length; at += 2) attrs.push(makeRun(range, String(tail[at]), String(tail[at + 1])));
  return new Selection(range, attrs);
}

/** A `rich` textarea's text and runs, kept current by the binding from
 * the deltas it delivers (docs/rich-text-plan.md R1). The marks CHAIN:
 * `new kaya.Document(text).bold([0, 6])`; a range is a [start, stop] pair
 * of UTF-8 byte offsets, as everywhere else in this binding. */
export class Document {
  text: string;
  runs: Run[];
  /** A `.kdoc`'s top-level members this kaya does not know, as one JSON
   * object's text; "" when none (docs/rich-document-plan.md RD17). */
  extra: string;

  constructor(text = "", runs: readonly Run[] = [], extra = "") {
    this.text = textValue("Document text", text);
    this.runs = runs.map((r) => ({ ...r }));
    this.extra = String(extra);
  }

  /** Value equality: the same text, the same runs in order and the same
   * extra (Rust's ==). */
  equals(other: Document): boolean {
    return this.text === other.text && this.extra === other.extra && this.runs.length === other.runs.length &&
      this.runs.every((r, i) => {
        const o = other.runs[i];
        return o !== undefined && r.range[0] === o.range[0] && r.range[1] === o.range[1] && r.name === o.name && r.value === o.value;
      });
  }

  /** One attribute over one range. Returns the document. */
  mark(span: Span, name: string, value: string | boolean): this {
    this.runs.push(makeRun(textRange("Document.mark", span), String(name), markValue("a run's value", value)));
    return this;
  }

  bold(span: readonly [number, number]): this {
    return this.mark(span, "bold", true);
  }

  italic(span: readonly [number, number]): this {
    return this.mark(span, "italic", true);
  }

  underline(span: readonly [number, number]): this {
    return this.mark(span, "underline", true);
  }

  strike(span: readonly [number, number]): this {
    return this.mark(span, "strike", true);
  }

  code(span: readonly [number, number]): this {
    return this.mark(span, "code", true);
  }

  link(span: readonly [number, number], url: string): this {
    return this.mark(span, "link", url);
  }

  /** A paragraph's kind; the range covers whole paragraphs or the core
   * refuses it, naming the byte. */
  block(span: readonly [number, number], kind: BlockName): this {
    return this.mark(span, "block", blockValue(kind));
  }

  /** A list item over whole paragraphs (docs/rich-document-plan.md RD2). */
  list(span: readonly [number, number], kind: ListKindName): this {
    return this.mark(span, "list", oneOf<ListKindName>("list kind", LIST_NAMES, kind));
  }

  /** An indent level, 1 to 8, over whole paragraphs (RD3). */
  indent(span: readonly [number, number], level: number): this {
    return this.mark(span, "indent", String(level));
  }

  /** A checklist item checked, over whole paragraphs. */
  checked(span: readonly [number, number]): this {
    return this.mark(span, "checked", true);
  }

  /** A numbered list's first number, on its first item. */
  start(span: readonly [number, number], first: number): this {
    return this.mark(span, "start", String(first));
  }

  align(span: readonly [number, number], align: ParagraphAlignName): this {
    return this.mark(span, "align", oneOf<ParagraphAlignName>("paragraph alignment", PARAGRAPH_ALIGN_NAMES, align));
  }

  /** A text colour, `#RRGGBB` as it reads on a light page (RD4, RD5). */
  color(span: readonly [number, number], rgb: string): this {
    return this.mark(span, "color", String(rgb).toUpperCase());
  }

  /** A highlighter's ground behind the span (docs/highlight-plan.md H7). */
  highlight(span: readonly [number, number], color: HighlightColorName): this {
    return this.mark(span, "highlight", oneOf<HighlightColorName>("highlight colour", HIGHLIGHT_NAMES, color));
  }

  /** A `.kdoc` file's bytes read; throws the core's one sentence when they
   * are not one, or name a newer major version
   * (docs/rich-document-plan.md §4). */
  static fromKdoc(bytes: Uint8Array): Kdoc {
    const values = runtime.kdocRead(bytes);
    if (values[0] !== "") throw new Error(String(values[0]));
    const runs: Run[] = [];
    for (let at = 4; at + 3 < values.length; at += 4) {
      const range = decodedSpan("kdoc run", Number(values[at]), Number(values[at + 1]));
      runs.push(makeRun(range, String(values[at + 2]), String(values[at + 3])));
    }
    return { document: new Document(String(values[3]), runs, String(values[2])), readOnly: values[1] === "" ? null : String(values[1]) };
  }

  /** The document as a `.kdoc` file, the same bytes in nine bindings
   * (RD13); throws naming the run when it breaks a wall setDocument
   * holds. */
  toKdoc(): Uint8Array {
    const values = runtime.kdocWrite(documentBytes(this));
    if (values[0] !== "") throw new Error(`kaya: toKdoc: ${String(values[0])}`);
    return new Uint8Array(Buffer.from(String(values[1]), "utf8"));
  }

  /** The value `name` carries at a byte offset, or null. */
  attrAt(byte: number, name: string): string | null {
    for (const run of this.runs) {
      if (run.name === name && run.range[0] <= byte && byte < run.range[1]) return run.value;
    }
    return null;
  }
}

/** What provoked an edit the widget reports (docs/rich-text-plan.md §2;
 * the review page's ruling 3, 2026-09-14). */
export const EditSource = Object.freeze({
  USER: "user",
  IME_COMMIT: "ime_commit",
  PASTE: "paste",
  NATIVE_UNDO: "native_undo",
  DROP: "drop",
} as const);
export type EditSourceName = (typeof EditSource)[keyof typeof EditSource];

const EDIT_SOURCES: ReadonlyMap<number, EditSourceName> = new Map([
  [wire.EDIT_SOURCE_USER, "user"],
  [wire.EDIT_SOURCE_IME_COMMIT, "ime_commit"],
  [wire.EDIT_SOURCE_PASTE, "paste"],
  [wire.EDIT_SOURCE_NATIVE_UNDO, "native_undo"],
  [wire.EDIT_SOURCE_DROP, "drop"],
] as const);

function editSource(source: number): EditSourceName {
  const name = EDIT_SOURCES.get(source);
  if (name === undefined) throw new Error(`kaya: text_edited carries edit source ${source}, which this build does not know`);
  return name;
}

/** Replace `start..end` with `inserted`, whose `runs` carry offsets
 * RELATIVE to the inserted text (docs/rich-text-plan.md R1). `source` is
 * what provoked an edit the widget delivered and undefined on one the app
 * builds; applyEdit sends nothing of it. */
export class Edit {
  range: Span;
  inserted: string;
  runs: Run[];
  source?: EditSourceName;

  constructor(range: Span, inserted = "", runs: readonly Run[] = []) {
    this.range = range;
    this.inserted = textValue("Edit text", inserted);
    this.runs = runs.map((r) => ({ ...r }));
  }

  static insert(at: number, text: string): Edit {
    return new Edit([at, at], text);
  }

  static delete(span: Span): Edit {
    return new Edit(textRange("Edit.delete", span), "");
  }

  static replace(span: Span, text: string): Edit {
    return new Edit(textRange("Edit.replace", span), text);
  }

  /** One attribute over the INSERTED text's own offsets. Returns the
   * edit. */
  mark(span: Span, name: string, value: string | boolean): this {
    this.runs.push(makeRun(textRange("Edit.mark", span), String(name), markValue("a run's value", value)));
    return this;
  }
}

/** The core's normal form (crates/kaya/src/scene.rs, RichDoc::normalize),
 * so the mirror and the core's document spell one string. */
function normalizeRuns(runs: readonly Run[]): Run[] {
  const out: Run[] = [];
  for (const name of [...new Set(runs.map((r) => r.name))].sort()) {
    let painted: Run[] = [];
    for (const run of runs.filter((r) => r.name === name)) {
      if (run.range[0] >= run.range[1]) continue;
      const kept: Run[] = [];
      for (const old of painted) {
        if (old.range[1] <= run.range[0] || old.range[0] >= run.range[1]) {
          kept.push(old);
          continue;
        }
        if (old.range[0] < run.range[0]) kept.push(reSpan(old, [old.range[0], run.range[0]]));
        if (old.range[1] > run.range[1]) kept.push(reSpan(old, [run.range[1], old.range[1]]));
      }
      kept.push(run);
      painted = kept;
    }
    painted.sort((a, b) => a.range[0] - b.range[0]);
    const merged: Run[] = [];
    for (const run of painted) {
      const last = merged[merged.length - 1];
      if (last !== undefined && last.range[1] === run.range[0] && last.value === run.value) {
        merged[merged.length - 1] = reSpan(last, [last.range[0], run.range[1]]);
      } else merged.push(run);
    }
    out.push(...merged);
  }
  out.sort((a, b) => a.range[0] - b.range[0] || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  return out;
}

/** The decoder's flat run tail, read in FOURS. */
function runsFrom(flat: readonly wire.Decoded[]): Run[] {
  const runs: Run[] = [];
  for (let i = 0; i + 3 < flat.length; i += 4) {
    runs.push(makeRun([flat[i] as number, flat[i + 1] as number], flat[i + 2] as string, flat[i + 3] as string));
  }
  return runs;
}

/** `runsFrom`'s inverse: the wire's four values per run. */
function flatRuns(runs: readonly Run[]): wire.WireValue[] {
  const flat: wire.WireValue[] = [];
  for (const run of runs) flat.push(new I64(run.range[0]), new I64(run.range[1]), run.name, run.value);
  return flat;
}

/** Whether a byte offset falls on a code-point boundary (Rust's
 * str::is_char_boundary, in the unit the wire counts): past the end is
 * not one. */
function onBoundary(data: Buffer, at: number): boolean {
  if (at > data.length) return false;
  return at === data.length || (data[at]! & 0xc0) !== 0x80;
}

/** One edit folded into a document: runs before it keep, runs after it
 * shift, a run the edit falls inside is cut, and the inserted text's own
 * runs land relative to the edit (crates/kaya/src/app.rs, foldEdit). */
function foldEdit(doc: Document, range: Span, inserted: string, runs: readonly Run[]): void {
  const [start, stop] = range;
  const data = Buffer.from(doc.text, "utf8");
  const added = Buffer.from(inserted, "utf8");
  if (stop > data.length || !onBoundary(data, start) || !onBoundary(data, stop)) {
    // A mirror out of step with the core takes the edit whole rather
    // than splicing at an offset that means nothing here.
    doc.text = inserted;
    doc.runs = runs.map((r) => ({ ...r }));
    return;
  }
  const shift = added.length - (stop - start);
  const next: Run[] = [];
  for (const run of doc.runs) {
    if (run.range[0] < start) next.push(reSpan(run, [run.range[0], Math.min(run.range[1], start)]));
    if (run.range[1] > stop) next.push(reSpan(run, [Math.max(run.range[0], stop) + shift, run.range[1] + shift]));
  }
  for (const run of runs) next.push(reSpan(run, shifted(run.range, start)));
  doc.text = Buffer.concat([data.subarray(0, start), added, data.subarray(stop)]).toString("utf8");
  doc.runs = normalizeRuns(next);
}

/** One toolbar act folded into a document: the attribute put over the
 * range or taken off it, clipping THIS attribute's runs and no other
 * (crates/kaya/src/app.rs, foldFormat). */
function foldFormat(doc: Document, range: Span, name: string, value: string | null): void {
  const [start, stop] = range;
  if (start >= stop) return;
  const next: Run[] = [];
  for (const run of doc.runs) {
    if (run.name !== name || run.range[1] <= start || run.range[0] >= stop) {
      next.push(run);
      continue;
    }
    if (run.range[0] < start) next.push(reSpan(run, [run.range[0], start]));
    if (run.range[1] > stop) next.push(reSpan(run, [stop, run.range[1]]));
  }
  if (value !== null) next.push(makeRun(range, name, value));
  doc.runs = normalizeRuns(next);
}

/** Join an accept list: the closed kinds by name plus any custom ids,
 * space separated — ids carry NO SPACES. */
function acceptList(kinds: readonly string[]): string {
  const out: string[] = [];
  for (const kind of kinds) {
    const k = String(kind);
    if (!k || k.includes(" ")) {
      throw new Error(
        `kaya: ${JSON.stringify(k)} is not an accept-list entry — the closed kinds are 'text', 'html', 'image' and 'files', and a custom format id reaches the platform's own registry verbatim, so it carries no spaces`,
      );
    }
    out.push(k);
  }
  return out.join(" ");
}

export type CopyOptions = {
  text?: string;
  html?: string;
  image?: Uint8Array;
  files?: readonly (PickedFile | number)[];
  custom?: Readonly<Record<string, Uint8Array>>;
};

/** Put ONE clip on the system clipboard, offered in as many
 * representations as you fill in. A record and not a list. */
export function copy(opts: CopyOptions): void {
  const reps: wire.WireValue[] = [];
  let present = 0;
  const custom = Object.entries(opts.custom ?? {});
  const files = [...(opts.files ?? [])];
  for (const [ident, data] of custom) {
    acceptList([ident]);
    reps.push(ident, new BlobHandle(runtime.registerBlob(data)));
  }
  for (const picked of files) reps.push(new I64(typeof picked === "number" ? picked : picked.handle));
  if (opts.image !== undefined) {
    present |= wire.CLIP_IMAGE;
    reps.push(new BlobHandle(runtime.registerBlob(opts.image)));
  }
  if (opts.html !== undefined) {
    present |= wire.CLIP_HTML;
    reps.push(String(opts.html));
  }
  if (opts.text !== undefined) {
    present |= wire.CLIP_TEXT;
    reps.push(String(opts.text));
  }
  records().push(wire.tx_copy(present, files.length, custom.length, reps));
}

/** Read the clipboard OUTSIDE any paste gesture — THE PRIVILEGED ONE.
 * onResult(clip) fires exactly once with the sum or null. */
export function readClipboard(accepting: readonly string[], opts: { onResult: (clip: Clip | null) => void }): number;
export function readClipboard(accepting: readonly string[]): Promise<Clip | null>;
export function readClipboard(accepting: readonly string[], opts: { onResult?: (clip: Clip | null) => void } = {}): number | Promise<Clip | null> {
  const a = app();
  const request = a._next("clipboard");
  const show = (): void => {
    records().push(wire.tx_read_clipboard(request, acceptList(accepting)));
  };
  if (opts.onResult !== undefined) {
    a._clipboardHandlers.set(request, opts.onResult);
    show();
    return request;
  }
  return new Promise<Clip | null>((resolve) => {
    a._clipboardHandlers.set(request, resolve);
    show();
  });
}

// ---------------------------------------------------------------- menus

/** A live menu item in its OWN id space. One command identity: exactly
 * one parent or anchor, forever (append-only). */
export class MenuItem {
  readonly id: number;

  /** @internal */
  constructor(id: number) {
    this.id = id;
  }

  label(value: string | Signal<string>): void {
    if (value instanceof Signal) records().push(wire.tx_bind_menu_label(this.id, value.id));
    else records().push(wire.tx_set_menu_label(this.id, textValue("menu label", value)));
  }

  enabled(value: boolean | Signal<boolean>): void {
    if (value instanceof Signal) records().push(wire.tx_bind_menu_enabled(this.id, value.id));
    else records().push(wire.tx_set_menu_enabled(this.id, Boolean(value)));
  }

  /** A toggle's state (toggle items only): QUIET, no menu_toggled echo. */
  checked(value: boolean | Signal<boolean>): void {
    if (value instanceof Signal) records().push(wire.tx_bind_menu_checked(this.id, value.id));
    else records().push(wire.tx_set_menu_checked(this.id, Boolean(value)));
  }

  /** A radio group's selected option index (radio groups only). QUIET. */
  value(v: number | Signal<number>): void {
    if (v instanceof Signal) records().push(wire.tx_bind_menu_value(this.id, v.id));
    else records().push(wire.tx_set_menu_value(this.id, Number(v)));
  }

  icon(data: Uint8Array): void {
    records().push(wire.tx_set_menu_icon(this.id, runtime.registerBlob(data)));
  }

  symbol(symbol: SymbolValue | SymbolName): void {
    records().push(wire.tx_set_menu_symbol(this.id, symbolValue(symbol)));
  }

  primary(on: boolean): void {
    records().push(wire.tx_set_menu_primary(this.id, Boolean(on)));
  }

  /** Make this context action a swipe on its row: at most one item per edge
   * takes the full swipe. Where a platform has no row swipe the action stays
   * in the context menu, which it always is (docs/swipe-actions-plan.md
   * R1-R3). Context actions only. Const-only. */
  swipe(swipe: Swipe): void {
    records().push(wire.tx_set_menu_swipe(this.id, vocab(SWIPES, "swipe", swipe, '"trailing_full"')));
  }

  /** Put this top-level window menu's items on the bar above a software
   * keyboard while a textarea is edited; inert where there is no software
   * keyboard (docs/phone-format-plan.md §2). Top-level window menus only
   * (root-checked). Const-only. */
  keyboardBar(on: boolean): void {
    records().push(wire.tx_set_menu_keyboard_bar(this.id, on));
  }

  role(name: MenuRole): void {
    records().push(wire.tx_set_menu_role(this.id, menuRoleValue(name)));
  }

  shortcut(spelling: string): void {
    records().push(wire.tx_set_menu_shortcut(this.id, spelling));
  }

  /** Reopen this RETAINED grouping node — the append-at-any-time
   * discipline. */
  append<T = void>(body: (menu: MenuItem) => T): T {
    return new MenuScope(["item", this.id], true).run(body, this);
  }
}

/** A context catalog built free of any anchor, for a template node. */
export class ContextCatalog {
  /** @internal */ readonly _roots: number[] = [];
  /** @internal */ _attached = false;
  /** @internal */ _owner: Collection<unknown, unknown> | null = null;
}

type Seat = ["item", number] | ["widget", number] | ["free", ContextCatalog];

/** A scope whose creators seat under one menu anchor. shortcutOk carries
 * the one anchor-dependent rule to record time. onExit runs after the
 * body's children recorded — THE RADIO VALUE'S SEAT. */
class MenuScope {
  readonly _seat: Seat;
  readonly _shortcutOk: boolean;
  private readonly _onExit: (() => void) | null;

  constructor(seat: Seat, shortcutOk: boolean, onExit: (() => void) | null = null) {
    this._seat = seat;
    this._shortcutOk = shortcutOk;
    this._onExit = onExit;
  }

  run<T, A>(body: (anchor: A) => T, anchor: A): T {
    _menuScopes.push(this);
    let out: T;
    try {
      out = body(anchor);
    } finally {
      _menuScopes.pop();
    }
    if (this._onExit !== null) this._onExit();
    return out;
  }
}

/** Create one menu item in its own id space; menu records are live-zone
 * only. */
function menuCreate(kind: number, label?: string | Signal<string>): MenuItem {
  if (_tplDepth > 0) {
    throw new Error(
      "kaya: menu items are live — build the context catalog in the live zone (kaya.contextCatalog) and attach it inside the template with node.contextMenu(catalog)",
    );
  }
  const item = new MenuItem(app()._next("menu_item"));
  records().push(wire.tx_menu_item_create(item.id, kind));
  if (label !== undefined) item.label(label);
  return item;
}

/** Seat a just-created item under the open scope's anchor and return the
 * scope (for the shortcut rule). */
function menuSeat(item: MenuItem): MenuScope {
  const scope = _menuScopes[_menuScopes.length - 1];
  if (scope === undefined) {
    throw new Error(
      "kaya: menu items declare inside a menu scope — app.menu()/app.radioGroup() for the window catalog, widget.contextMenu() or kaya.contextCatalog() for a context anchor",
    );
  }
  const [kind, target] = scope._seat;
  if (kind === "item") {
    records().push(wire.tx_menu_item_append(target, item.id));
    // A NESTED submenu seats its items on the PARENT ITEM, so the
    // catalog rides the chain: the parent's entry is already resolved
    // (docs/deferred.md, R2 gap (b)).
    const inherited = app()._itemCatalogs.get(target);
    if (inherited !== undefined) app()._itemCatalogs.set(item.id, inherited);
  } else if (kind === "widget") {
    records().push(wire.tx_context_attach(target, item.id));
  } else {
    target._roots.push(item.id);
    app()._itemCatalogs.set(item.id, target);
  }
  return scope;
}

export const ACCEPT_TEXT = "text";
export const ACCEPT_HTML = "html";
export const ACCEPT_IMAGE = "image";
export const ACCEPT_FILES = "files";

/** The drag operation vocabulary (docs/dnd-plan.md D3), named for the
 * accept list's reason: a bare string that is neither of these is a
 * silent no-op everywhere, so `operationMask` refuses it by name. */
export const OP_COPY = "copy";
export const OP_MOVE = "move";


function menuRequireCatalog(scope: MenuScope): void {
  if (!scope._shortcutOk) {
    throw new Error("kaya: a context item takes no shortcut — a shortcut needs a window catalog as its native dispatch home");
  }
}

export type ItemOptions = {
  shortcut?: string;
  enabled?: boolean | Signal<boolean>;
  icon?: Uint8Array;
  symbol?: SymbolValue | SymbolName;
  primary?: boolean;
  role?: MenuRole;
  onActivate?: Handler;
};

/** An action — a leaf command firing exactly one menu_activated
 * occurrence. On a template-node catalog the handler receives the
 * stamped copy's keys. */
export function item(label: string | Signal<string>, opts: ItemOptions = {}): MenuItem {
  const it = menuCreate(wire.MENU_KIND_ACTION, label);
  const scope = menuSeat(it);
  if (opts.shortcut !== undefined) {
    menuRequireCatalog(scope);
    it.shortcut(opts.shortcut);
  }
  if (opts.enabled !== undefined) it.enabled(opts.enabled);
  if (opts.icon !== undefined) it.icon(opts.icon);
  if (opts.symbol !== undefined) it.symbol(opts.symbol);
  if (opts.primary !== undefined) it.primary(opts.primary);
  if (opts.role !== undefined) {
    if (!scope._shortcutOk) throw new Error("kaya: a context item takes no role — a role names a standard command in the window catalog");
    it.role(opts.role);
  }
  if (opts.onActivate !== undefined) app()._menuHandlers.set(menuKey(wire.OCC_MENU_ACTIVATED, it.id), opts.onActivate);
  return it;
}

export type ToggleOptions = {
  checked?: boolean | Signal<boolean>;
  enabled?: boolean | Signal<boolean>;
  icon?: Uint8Array;
  symbol?: SymbolValue | SymbolName;
  shortcut?: string;
  onToggle?: Handler;
};

/** A toggle — a stateful leaf reusing the Checkbox contract. */
export function toggle(label: string | Signal<string>, opts: ToggleOptions = {}): MenuItem {
  const it = menuCreate(wire.MENU_KIND_TOGGLE, label);
  const scope = menuSeat(it);
  if (opts.shortcut !== undefined) {
    menuRequireCatalog(scope);
    it.shortcut(opts.shortcut);
  }
  if (opts.checked !== undefined) it.checked(opts.checked);
  if (opts.enabled !== undefined) it.enabled(opts.enabled);
  if (opts.icon !== undefined) it.icon(opts.icon);
  if (opts.symbol !== undefined) it.symbol(opts.symbol);
  if (opts.onToggle !== undefined) app()._menuHandlers.set(menuKey(wire.OCC_MENU_TOGGLED, it.id), opts.onToggle);
  return it;
}

export type OptionOptions = { enabled?: boolean | Signal<boolean>; icon?: Uint8Array; symbol?: SymbolValue | SymbolName; shortcut?: string };

/** One labeled radio option, appended in declaration order — the order
 * IS the index vocabulary the group's value selects over. */
export function option(label: string | Signal<string>, opts: OptionOptions = {}): MenuItem {
  const it = menuCreate(wire.MENU_KIND_RADIO_OPTION, label);
  const scope = menuSeat(it);
  if (opts.shortcut !== undefined) {
    menuRequireCatalog(scope);
    it.shortcut(opts.shortcut);
  }
  if (opts.enabled !== undefined) it.enabled(opts.enabled);
  if (opts.icon !== undefined) it.icon(opts.icon);
  if (opts.symbol !== undefined) it.symbol(opts.symbol);
  return it;
}

/** Native grouping chrome: no label, no props, no handle kept. */
export function separator(): void {
  menuSeat(menuCreate(wire.MENU_KIND_SEPARATOR));
}

export type MenuOptions = { enabled?: boolean | Signal<boolean>; icon?: Uint8Array; symbol?: SymbolValue | SymbolName };

/** A NESTED menu — grouping, never navigation — inside an open menu
 * scope. Bar-level menus are `app.menu`. */
export function menu<T = void>(label: string | Signal<string>, optsOrBody: MenuOptions | ((menu: MenuItem) => T), body?: (menu: MenuItem) => T): T {
  const [opts, run] = optsAndBody<MenuOptions, MenuItem, T>(optsOrBody, body);
  const it = menuCreate(wire.MENU_KIND_MENU, label);
  const scope = menuSeat(it);
  if (opts.enabled !== undefined) it.enabled(opts.enabled);
  if (opts.icon !== undefined) it.icon(opts.icon);
  if (opts.symbol !== undefined) it.symbol(opts.symbol);
  return new MenuScope(["item", it.id], scope._shortcutOk).run(run, it);
}

export type RadioGroupOptions = MenuOptions & { value?: number | Signal<number>; onSelect?: Handler };

/** A NESTED radio group, declaring only kaya.option children. `value` is
 * the selected 0-based index; onSelect receives each USER pick. */
export function radioGroup<T = void>(label: string | Signal<string>, optsOrBody: RadioGroupOptions | ((group: MenuItem) => T), body?: (group: MenuItem) => T): T {
  const [opts, run] = optsAndBody<RadioGroupOptions, MenuItem, T>(optsOrBody, body);
  const it = menuCreate(wire.MENU_KIND_RADIO_GROUP, label);
  const scope = menuSeat(it);
  if (opts.enabled !== undefined) it.enabled(opts.enabled);
  if (opts.icon !== undefined) it.icon(opts.icon);
  if (opts.symbol !== undefined) it.symbol(opts.symbol);
  if (opts.onSelect !== undefined) app()._menuHandlers.set(menuKey(wire.OCC_MENU_VALUE_CHANGED, it.id), opts.onSelect);
  // value lands at scope exit, AFTER the option children: the index
  // addresses options, and the root judges its domain at the record.
  const value = opts.value;
  return new MenuScope(["item", it.id], scope._shortcutOk, value !== undefined ? () => it.value(value) : null).run(run, it);
}

/** Build a context catalog UNANCHORED — free root items for a
 * template-node anchor, built in the LIVE zone. */
export function contextCatalog<T = void>(body: (catalog: ContextCatalog) => T): T {
  const catalog = new ContextCatalog();
  return new MenuScope(["free", catalog], false).run(body, catalog);
}

function optsAndBody<O extends object, A, T>(optsOrBody: O | ((a: A) => T) | undefined, body: ((a: A) => T) | undefined): [O, (a: A) => T] {
  if (typeof optsOrBody === "function") return [{} as O, optsOrBody];
  if (body === undefined) throw new TypeError("kaya: this construct takes its body last: name(opts, () => {...})");
  return [optsOrBody ?? ({} as O), body];
}

function menuKey(kind: number, id: number): string {
  return `${kind}:${id}`;
}

/** Request the primary surface's content size (DIP). ADVISORY. */
export function windowSize(width: number, height: number): void {
  records().push(wire.tx_set_window_width(0, Number(width)));
  records().push(wire.tx_set_window_height(0, Number(height)));
}

// ---------------------------------------------------------------- brand

function accent(what: string, value: unknown): number {
  if (typeof value !== "number" || !Number.isInteger(value)) {
    throw new TypeError(
      `kaya: brand accent ${what} takes one packed sRGB int (0x3584E4), not ${runtime.describe(value)} — brand is identity, set once before the first mount, so it is never a signal`,
    );
  }
  if (value < 0 || value > 0xffffffff) {
    throw new RangeError(`kaya: brand accent ${what} is 0x${value.toString(16)}, which does not fit the wire's u32 — the accent is one packed sRGB hex (0x3584E4)`);
  }
  return value;
}

/** REQUEST the app's brand accent (docs/styling-plan.md D1/D2): one hex
 * is the whole call; `light`/`dark` for a per-appearance variant. Set
 * once, before the first mount. */
export function brandAccent(seed: number, opts: { light?: number; dark?: number } = {}): void {
  const mask = (opts.light !== undefined ? 1 : 0) | (opts.dark !== undefined ? 2 : 0);
  records().push(
    wire.tx_set_brand_accent(accent("seed", seed), mask, opts.light !== undefined ? accent("light", opts.light) : 0, opts.dark !== undefined ? accent("dark", opts.dark) : 0),
  );
}

/** WHICH PLATFORM A PER-PLATFORM BRAND VALUE IS FOR (spec enum
 * "platform"). An app names these, it never asks which one it is. */
export const Platform = Object.freeze({
  MAC: wire.PLATFORM_MAC,
  IOS: wire.PLATFORM_IOS,
  LINUX: wire.PLATFORM_LINUX,
  WINDOWS: wire.PLATFORM_WINDOWS,
  ANDROID: wire.PLATFORM_ANDROID,
});
export type PlatformValue = (typeof Platform)[keyof typeof Platform];
export type PlatformName = "mac" | "ios" | "linux" | "windows" | "android";

const PLATFORM_NAMES: Record<string, number> = Object.fromEntries(Object.entries(Platform).map(([name, value]) => [name.toLowerCase(), value]));
const PLATFORM_NAME_OF: Record<number, string> = Object.fromEntries(Object.entries(PLATFORM_NAMES).map(([name, value]) => [value, name]));

function platformValue(platform: unknown): number {
  if (typeof platform === "string") {
    const value = PLATFORM_NAMES[platform];
    if (value === undefined) throw new Error(`kaya: brandTypeface: ${JSON.stringify(platform)} is not a platform — the vocabulary is ${JSON.stringify(Object.keys(PLATFORM_NAMES).sort())}`);
    return value;
  }
  if (typeof platform !== "number" || !Object.values(PLATFORM_NAMES).includes(platform)) {
    throw new TypeError(
      `kaya: brandTypeface: a per-platform key is kaya.Platform.LINUX or its name, not ${runtime.describe(platform)} — an app names the platforms it has a family for; it never asks which one it is`,
    );
  }
  return platform;
}

/** A window's named size class (spec enum "size_class"): what
 * `row({stackWhen})` speaks in place of an author-invented width. */
export class SizeClass {
  /** @internal */ readonly _tag: number;
  private readonly _name: string;

  /** @internal */
  constructor(tag: number, name: string) {
    this._tag = tag;
    this._name = name;
  }

  toString(): string {
    return `kaya.${this._name}`;
  }
}

/** The one size class an app can name today (`stackWhen: kaya.COMPACT`). */
export const COMPACT: SizeClass = new SizeClass(wire.SIZE_CLASS_COMPACT, "COMPACT");

// --------------------------------------------------------------- assets

/** One open asset: the bytes of a file the app's own BUILD shipped, held
 * by the core (docs/assets-plan.md). Two redemptions: hand it to kaya
 * (`font`, `icon`, `kaya.image(asset)`) or read it (`bytes()`). */
export class Asset {
  private _handle: number;
  private readonly _name: string;

  /** @internal */
  constructor(handle: number, name: string) {
    this._handle = handle;
    this._name = name;
  }

  /** The name this asset was asked for — never a path. */
  get name(): string {
    return this._name;
  }

  /** The asset's bytes, copied out of core memory. Throws if closed. */
  bytes(): Uint8Array {
    this._alive("bytes()");
    return runtime.assetBytes(this._handle);
  }

  /** @internal THE BLOB REDEMPTION: no copy, nothing through JS. */
  _blob(): number {
    this._alive("a blob redemption");
    return runtime.assetBlob(this._handle);
  }

  /** Release the core's handle. Idempotent. */
  close(): void {
    const handle = this._handle;
    this._handle = 0;
    if (handle) runtime.assetRelease(handle);
  }

  private _alive(what: string): void {
    if (!this._handle) {
      throw new Error(
        `kaya: ${what} on a closed asset (${JSON.stringify(this._name)}) — the handle was released, and the bytes it borrowed are the core's. Read before close(), or keep the bytes rather than the asset.`,
      );
    }
  }

  get length(): number {
    this._alive("length");
    return runtime.assetLen(this._handle);
  }

  [Symbol.dispose](): void {
    this.close();
  }

  toString(): string {
    return `Asset(name=${JSON.stringify(this._name)}, ${this._handle ? `${this.length} bytes` : "closed"})`;
  }
}

/** Open an asset — a file the app's own BUILD shipped beside it, named by
 * a relative path under the asset root. A MISS THROWS, WITH THE CORE'S
 * SENTENCE AND NOTHING ADDED. Each call reads. */
export function asset(name: string): Asset {
  if (typeof name !== "string") {
    throw new TypeError(
      `kaya: asset() takes a name as a string ('fonts/sora-wght.ttf'), not ${runtime.describe(name)} — a relative path under the asset root, spelled with '/' on every platform`,
    );
  }
  const handle = runtime.assetOpen(name);
  if (handle) return new Asset(handle, name);
  const sentence = runtime.assetMissSentence(name);
  throw new Error(
    sentence ||
      `kaya: asset(${JSON.stringify(name)}) did not open, and the core's own why-not answers that it resolves — those two facts were measured a moment apart, and this binding has nothing further to report`,
  );
}

/** Why `asset(name)` would fail — the sentence it would throw, handed
 * over without throwing. `""` means the name resolves. */
export function assetMissSentence(name: string): string {
  if (typeof name !== "string") {
    throw new TypeError(
      `kaya: assetMissSentence() takes a name as a string ('fonts/sora-wght.ttf'), not ${runtime.describe(name)} — a relative path under the asset root, spelled with '/' on every platform`,
    );
  }
  return runtime.assetMissSentence(name);
}

/** The one place a blob-taking consumer turns its argument into a
 * handle: an Asset redeems, bytes register. */
function blobOf(source: Asset | Uint8Array): number {
  return source instanceof Asset ? source._blob() : runtime.registerBlob(source);
}

function typefaceFamily(what: string, family: unknown): string {
  if (typeof family !== "string") {
    throw new TypeError(`kaya: brandTypeface ${what} takes a family NAME as a string ('Georgia'), not ${runtime.describe(family)} — a font FILE's bytes ride the font slot, which is a different thing`);
  }
  return family;
}

export type TypefaceOptions = { platforms?: Readonly<Record<string, string>> | ReadonlyMap<PlatformValue | PlatformName, string>; font?: Asset | Uint8Array };

/** REQUEST the app's brand typeface (docs/styling-plan.md Slice 2b): one
 * family name is the whole call. Per-platform rows travel unresolved;
 * font bytes ride the blob channel. Set once, before the first mount. */
/** Register a font FILE the app ships, so a `family` naming its family resolves on every platform (docs/looks-plan.md §3.7). */
export function registerTypeface(font: Asset): void {
  if (!(font instanceof Asset)) {
    throw new TypeError(`kaya: registerTypeface takes the font file as kaya.asset('fonts/...'), not ${runtime.describe(font)}`);
  }
  records().push(wire.tx_register_typeface(new BlobHandle(blobOf(font))));
}

export function brandTypeface(family: string, opts: TypefaceOptions = {}): void {
  const pairs: wire.WireValue[] = [];
  if (opts.platforms !== undefined) {
    const entries = opts.platforms instanceof Map ? [...opts.platforms.entries()] : Object.entries(opts.platforms);
    for (const [key, value] of entries) {
      const tag = platformValue(key);
      pairs.push(new I64(tag));
      pairs.push(typefaceFamily(`family for ${PLATFORM_NAME_OF[tag] ?? tag}`, value));
    }
  }
  if (opts.font !== undefined && !(opts.font instanceof Asset || opts.font instanceof Uint8Array)) {
    throw new TypeError(
      `kaya: brandTypeface font takes a font FILE's bytes, not ${runtime.describe(opts.font)} — a family NAME is the first argument, and a font the app's BUILD shipped is kaya.asset('fonts/...')`,
    );
  }
  records().push(
    wire.tx_set_brand_typeface(opts.font !== undefined ? 1 : 0, typefaceFamily("family", family), pairs, opts.font !== undefined ? new BlobHandle(blobOf(opts.font)) : ""),
  );
}

/** DECLARE the app's identity (docs/app-identity-plan.md,
 * docs/tasks-s3-plan.md N4). NO ARGUMENTS: the name it goes by, the
 * picture that stands for it and the reverse-DNS id it registers under
 * are the asset root's own identity.toml, which the BUILD already reads,
 * and the core reads the same file. Set ONCE, before the first mount.
 * 
 * STILL AN EXPLICIT CALL, because declaring an identity is a POLICY: a
 * declared app is a Dock app on macOS (ruling 1), so an app that wants
 * the platform's own identity declares none at all. */
export function appIdentity(): void {
  // THE SLOTS RIDE EMPTY and the root fills them: mask 0, no name, no
  // blob. The record's shape is fixed, so the icon slot is written
  // either way, as an empty Str.
  records().push(wire.tx_set_app_identity(0, "", ""));
}

/** Make THIS transaction one undoable step in `window`'s history, under
 * `label` — one call, the app's whole undo surface (docs/undo-plan.md
 * D2). The marker goes AT THE HEAD of the batch wherever this call sits. */
export function undoable(label: string, window = 0): void {
  const text = textValue("undoable", label);
  if (!text) {
    throw new Error(
      "kaya: an undo group needs a name — the EMPTY label is taken: it is how a typing episode identifies itself on the same occurrence, so an anonymous group would be indistinguishable from the native tier",
    );
  }
  const recs = records();
  const head = recs[0];
  if (head !== undefined && head[4] === (wire.TX_UNDO_GROUP & 0xff) && head[5] === wire.TX_UNDO_GROUP >> 8) {
    throw new Error("kaya: this transaction is already an undo group — one name per step");
  }
  recs.unshift(wire.tx_undo_group(window, text));
}

/** WHAT THIS HOST CAN DO. Named booleans, never the bits. CAPABILITIES
 * INFORM; WALLS REFUSE. */
export type Capabilities = {
  readonly auxWindows: boolean;
  readonly notifications: boolean;
  readonly badge: boolean;
  readonly emojiPicker: boolean;
  readonly notificationReply: boolean;
};

/** This host's capabilities, constant for the life of the process. */
export function capabilities(): Capabilities {
  const bits = runtime.capabilityBits();
  return Object.freeze({
    auxWindows: (bits & runtime.CAP_AUX_WINDOWS) !== 0,
    notifications: (bits & runtime.CAP_NOTIFICATIONS) !== 0,
    badge: (bits & runtime.CAP_BADGE) !== 0,
    emojiPicker: (bits & runtime.CAP_EMOJI_PICKER) !== 0,
    notificationReply: (bits & runtime.CAP_NOTIFICATION_REPLY) !== 0,
  });
}

/** The app's OWN writable directory (docs/tasks-s4-plan.md P1):
 * Application Support/<id> on macOS, Documents on iOS, the files
 * directory on Android, $XDG_DATA_HOME/<id> on Linux,
 * %LOCALAPPDATA%\<id> on Windows. Created on first ask.
 *
 * KAYA OWNS THE PLACE AND NOTHING ELSE: the app's document is the app's,
 * written the standard way (better-sqlite3 is the recommendation).
 * Settings are small and typed and belong in prefs().
 *
 * THROWS where the platform has handed no directory over — an error
 * state a guest cannot plan around, so all nine bindings refuse rather
 * than answering an absent value (ruled 2026-09-09). */
export function appDataDir(): string {
  const dir = runtime.appDataDir();
  if (dir === "") {
    throw new Error("kaya: app_data_dir asked before the platform handed one over (Android before attach)");
  }
  return dir;
}

/** The app's preferences store (docs/tasks-s4-plan.md P2/P3): a small
 * typed key-value record under the app's id, the platform's own where
 * the platform has one — UserDefaults on Apple, SharedPreferences on
 * Android, a key file on Linux and Windows.
 *
 * A PULL, NOT A SIGNAL: a setting is read when the app builds and
 * written when the user changes it. Every get takes the default it
 * answers when the key is absent OR holds another type. Writes are
 * durable when they return, and the store may be used from any thread. */
export type Prefs = {
  getString(key: string, def: string): string;
  getI64(key: string, def: number): number;
  getF64(key: string, def: number): number;
  getBool(key: string, def: boolean): boolean;
  setString(key: string, value: string): void;
  setI64(key: string, value: number): void;
  setF64(key: string, value: number): void;
  setBool(key: string, value: boolean): void;
  remove(key: string): void;
};

function prefKey(key: string): string {
  if (key === "") throw new Error("kaya: a preference key must not be empty");
  return key;
}

/** A guest may READ any key and WRITE any key kaya has not reserved
 * (docs/tasks-s4-plan.md P4: window memory lives under `kaya.`). */
function prefWriteKey(key: string): string {
  prefKey(key);
  if (key.startsWith("kaya.")) {
    throw new Error(`kaya: preference key "${key}" is reserved (the kaya. prefix is kaya's own)`);
  }
  return key;
}

const thePrefs: Prefs = Object.freeze({
  getString(key: string, def: string): string {
    return runtime.prefGetString(prefKey(key)) ?? def;
  },
  getI64(key: string, def: number): number {
    return runtime.prefGetI64(prefKey(key)) ?? def;
  },
  getF64(key: string, def: number): number {
    return runtime.prefGetF64(prefKey(key)) ?? def;
  },
  getBool(key: string, def: boolean): boolean {
    return runtime.prefGetBool(prefKey(key)) ?? def;
  },
  setString(key: string, value: string): void {
    runtime.prefSetString(prefWriteKey(key), String(value));
  },
  setI64(key: string, value: number): void {
    runtime.prefSetI64(prefWriteKey(key), Math.trunc(value));
  },
  setF64(key: string, value: number): void {
    runtime.prefSetF64(prefWriteKey(key), Number(value));
  },
  setBool(key: string, value: boolean): void {
    runtime.prefSetBool(prefWriteKey(key), Boolean(value));
  },
  remove(key: string): void {
    runtime.prefRemove(prefWriteKey(key));
  },
});

/** The app's preferences store — one per process. */
export function prefs(): Prefs {
  return thePrefs;
}

function sessionKey(key: string): string {
  if (key === "") throw new Error("kaya: a session key must not be empty");
  return key;
}

function sessionWriteKey(key: string): string {
  sessionKey(key);
  if (key.startsWith("kaya.")) {
    throw new Error(`kaya: session key "${key}" is reserved (the kaya. prefix is kaya's own)`);
  }
  return key;
}

function sessionScope(scope: number, id: number): Prefs {
  return Object.freeze({
    getString: (key: string, def: string): string => (runtime.sessionGet(scope, id, sessionKey(key), 0) as string | undefined) ?? def,
    getI64: (key: string, def: number): number => (runtime.sessionGet(scope, id, sessionKey(key), 1) as number | undefined) ?? def,
    getF64: (key: string, def: number): number => (runtime.sessionGet(scope, id, sessionKey(key), 2) as number | undefined) ?? def,
    getBool: (key: string, def: boolean): boolean => (runtime.sessionGet(scope, id, sessionKey(key), 3) as boolean | undefined) ?? def,
    setString: (key: string, value: string): void => runtime.sessionSet(scope, id, sessionWriteKey(key), 0, String(value)),
    setI64: (key: string, value: number): void => runtime.sessionSet(scope, id, sessionWriteKey(key), 1, Math.trunc(value)),
    setF64: (key: string, value: number): void => runtime.sessionSet(scope, id, sessionWriteKey(key), 2, Number(value)),
    setBool: (key: string, value: boolean): void => runtime.sessionSet(scope, id, sessionWriteKey(key), 3, Boolean(value)),
    remove: (key: string): void => runtime.sessionRemove(scope, id, sessionWriteKey(key)),
  });
}

/** The session store (docs/restoration-plan.md SR3): the preferences' four
 * types with a session's lifetime, scoped to the app, a window or a
 * document. The platform decides whether a launch continues the last
 * (`restored()`). Do not put secrets in it (SR7). `session` is the media
 * session's name here, as in Python. */
export function appSession(): Prefs {
  return sessionScope(0, 0);
}

/** A window's session scope, discarded with the window (SR9). */
export function windowSession(windowId: number): Prefs {
  return sessionScope(1, windowId);
}

/** A document's session scope, discarded with the document (SR9). */
export function documentSession(documentId: number): Prefs {
  return sessionScope(2, documentId);
}

/** Which launch this is (SR6). */
export function restored(): "fresh" | "resumed" | "recovered" {
  return (["fresh", "resumed", "recovered"] as const)[runtime.sessionRestored()] ?? "fresh";
}

/** One window as the last launch left it (SR9); activeDocument and section
 * are 0 for none. */
export type RestoredWindow = {
  readonly id: number;
  readonly documents: readonly number[];
  readonly activeDocument: number;
  readonly section: number;
  readonly depth: number;
};

/** The windows the last launch left, the primary first; empty on a fresh
 * launch. */
export function restoredWindows(): RestoredWindow[] {
  return runtime.sessionWindows().map(([id, activeDocument, section, depth, documents]) => ({ id, documents, activeDocument, section, depth }));
}

const REFUSALS = ["", "missing", "revoked", "provider_gone", "foreign", "cap"] as const;

/** A durable reference that did not mint or redeem (SR12). */
export class KayaReferenceError extends Error {
  readonly refusal: "missing" | "revoked" | "provider_gone" | "foreign" | "cap";

  /** @internal */
  constructor(code: number, message: string) {
    super(message);
    this.refusal = REFUSALS[code] as KayaReferenceError["refusal"];
  }
}

/** An ordinary picked file for a token `PickedFile.reference()` minted, at
 * this launch or an earlier one (SR11); throws KayaReferenceError. */
export function redeem(token: string): { file: PickedFile; token: string } {
  const [code, handle, text] = runtime.referenceRedeem(token);
  if (code !== 0) throw new KayaReferenceError(code, text);
  return { file: new PickedFile(handle, runtime.pickedText(handle, 0), runtime.pickedText(handle, 1)), token: text };
}

/** Releases a reference from kaya's durable count (SR13). */
export function forget(token: string): void {
  runtime.referenceForget(token);
}

/** How much of a date or time to write: the numeric form, the abbreviated
 * words, the full words (docs/compliance-plan.md §1.4). */
export type Length = "short" | "medium" | "long";

function lengthCode(length: unknown): number {
  const code = ({ short: 0, medium: 1, long: 2 } as Record<string, number>)[length as string];
  if (code === undefined) throw new RangeError(`kaya: length ${JSON.stringify(length)} is not one of short, medium, long`);
  return code;
}

function finiteNumber(what: string, v: unknown): number {
  if (typeof v !== "number" || !Number.isFinite(v)) throw new TypeError(`kaya: ${what} is a number, not ${runtime.describe(v)}`);
  return v;
}

/** What a number formatter may be told; an unstated digit count is the
 * platform's default. */
export type NumberOptions = { minFractionDigits?: number; maxFractionDigits?: number; grouping?: boolean };

function digitCount(what: string, v: unknown): number {
  if (v === undefined) return -1;
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v > 20) {
    throw new RangeError(`kaya: ${what} is a digit count in 0..20, not ${runtime.describe(v) === "number" ? String(v) : runtime.describe(v)}`);
  }
  return v;
}

/** Who the user is, as the platform reports it. */
export type Locale = {
  /** BCP-47, `en-US`. */
  readonly tag: string;
  /** 12 or 24. */
  readonly hourCycle: number;
  /** 1 Monday … 7 Sunday. */
  readonly firstWeekday: number;
  /** CLDR's calendar name: `gregorian`, `japanese`, … */
  readonly calendar: string;
  /** CLDR's numbering system: `latn`, `arab`, … */
  readonly numbering: string;
};

/** The formatter door (docs/compliance-plan.md §1.4, §2.3): dates, times,
 * numbers, percentages and money written the way the user's platform
 * writes them, by the platform's own formatter. Pure functions, any
 * thread, no transaction; `kaya.fmt.date(d, "medium")`. */
const fmtDoor = Object.freeze({
  timecode(frames: number, rate: TimecodeRate): string {
    timecodeRate(rate);
    if (!Number.isSafeInteger(frames)) throw new RangeError(`kaya: timecode frames must be a safe integer, got ${frames}`);
    return runtime.fmtTimecode(frames, rate.numerator, rate.denominator, rate.drop);
  },
  duration(ms: number): string {
    if (!Number.isSafeInteger(ms)) throw new RangeError(`kaya: duration ms must be a safe integer, got ${ms}`);
    return runtime.fmtDuration(ms);
  },
  parseTimecode(text: string, rate: TimecodeRate): number | null {
    timecodeRate(rate);
    runtime.fmtTimecode(0, rate.numerator, rate.denominator, rate.drop);
    if (text.includes("\0")) return null;
    const value = runtime.fmtParseTimecode(text, rate.numerator, rate.denominator, rate.drop);
    return value < 0 ? null : value;
  },
  /** The date, in the process locale. */
  date(value: CivilDate, length: Length = "medium"): string {
    return runtime.fmtDate(wire.pack_date(...dateParts("fmt.date's value", value)), lengthCode(length));
  },
  /** The date with its weekday and no year (`Mon, Sep 7` in en-US). */
  dateWeekday(value: CivilDate): string {
    return runtime.fmtDateWeekday(wire.pack_date(...dateParts("fmt.dateWeekday's value", value)));
  },
  /** The time, in the process locale and the user's hour cycle. */
  time(value: CivilTime, length: Length = "short"): string {
    return runtime.fmtTime(wire.pack_time(...timeParts("fmt.time's value", value)), lengthCode(length));
  },
  /** The date and the time together, one length for both. */
  dateTime(date: CivilDate, time: CivilTime, length: Length = "medium"): string {
    return runtime.fmtDateTime(
      wire.pack_date(...dateParts("fmt.dateTime's date", date)),
      wire.pack_time(...timeParts("fmt.dateTime's time", time)),
      lengthCode(length),
    );
  },
  /** A number with the locale's separators. */
  number(value: number, opts: NumberOptions = {}): string {
    return runtime.fmtNumber(
      finiteNumber("fmt.number's value", value),
      digitCount("minFractionDigits", opts.minFractionDigits),
      digitCount("maxFractionDigits", opts.maxFractionDigits),
      opts.grouping ?? true,
    );
  },
  /** A fraction as the locale's percentage: 0.256 is `26%` in en-US. */
  percent(value: number, opts: NumberOptions = {}): string {
    return runtime.fmtPercent(
      finiteNumber("fmt.percent's value", value),
      digitCount("minFractionDigits", opts.minFractionDigits),
      digitCount("maxFractionDigits", opts.maxFractionDigits),
      opts.grouping ?? true,
    );
  },
  /** An amount in the currency named by its ISO 4217 code (`USD`). */
  currency(value: number, code: string): string {
    if (typeof code !== "string" || !/^[A-Za-z]{3}$/.test(code)) {
      throw new RangeError(`kaya: a currency is its three-letter ISO 4217 code, not ${JSON.stringify(code)}`);
    }
    return runtime.fmtCurrency(finiteNumber("fmt.currency's value", value), code);
  },
  /** The process locale and its settings, asked of the platform each time. */
  locale(): Locale {
    const [tag, cycle, first, calendar, numbering] = runtime.localeLine().split(" ", 5);
    return { tag: tag ?? "", hourCycle: Number(cycle), firstWeekday: Number(first), calendar: calendar ?? "", numbering: numbering ?? "" };
  },
  /** The layout direction the locale asks for. */
  direction(): "ltr" | "rtl" {
    return runtime.direction() === 1 ? "rtl" : "ltr";
  },
  /** The text scale the platform reported, 1.0 until one does. */
  textScale(): number {
    return runtime.textScale();
  },
});

/** ONE NAME, TWO USES: `kaya.fmt\`${count} items\`` is the derived-string
 * template tag above, and `kaya.fmt.date(d, "medium")` is the formatter
 * door — the door's calls ride the tag as properties, since the plan's
 * spelling and the tag's predate each other (docs/compliance-plan.md §1.4). */
export const fmt: typeof fmtTemplate & typeof fmtDoor = Object.assign(fmtTemplate, fmtDoor);

/** Load the app's catalog, `l10n/<app>.<locale>.ftl` under the asset root
 * with the fallback chain (docs/compliance-plan.md §2.4). Once, at
 * startup, before any tr. */
export function catalog(app: string): void {
  if (typeof app !== "string" || app === "") throw new TypeError(`kaya: catalog takes the app's name, not ${runtime.describe(app)}`);
  runtime.catalog(app);
}

/** A placeable's value: an integer, a float, a string, a civil date or a
 * civil time. A number that is whole travels as an integer, which is what
 * a plural selector needs; a fraction as a float. */
export type TrArg = number | string | CivilDate | CivilTime;

function trArg(name: string, v: unknown): [string, number, number, number, string] {
  if (typeof v === "number") {
    if (!Number.isFinite(v)) throw new TypeError(`kaya: tr's argument ${JSON.stringify(name)} is not a finite number`);
    return Number.isInteger(v) ? [name, runtime.TR_INT, v, 0, ""] : [name, runtime.TR_FLOAT, 0, v, ""];
  }
  if (typeof v === "string") return [name, runtime.TR_STR, 0, 0, v];
  if (typeof v === "object" && v !== null && "hour" in v && !("year" in v)) {
    return [name, runtime.TR_TIME, wire.pack_time(...timeParts(`tr's argument ${JSON.stringify(name)}`, v)), 0, ""];
  }
  if (typeof v === "object" && v !== null && "year" in v) {
    return [name, runtime.TR_DATE, wire.pack_date(...dateParts(`tr's argument ${JSON.stringify(name)}`, v)), 0, ""];
  }
  throw new TypeError(
    `kaya: tr's argument ${JSON.stringify(name)} is ${runtime.describe(v)}; a placeable is a number, a string, a civil date or a civil time`,
  );
}

/** The message `key` from the loaded catalog with its placeables filled:
 * `kaya.tr("tasks-due", { count: 3, date: d })`. Numbers and dates inside
 * the message are written through the formatter door; a missing key or
 * argument is the core's own refusal naming it. */
export function tr(key: string, args: Record<string, TrArg> = {}): string {
  if (typeof key !== "string" || key === "") throw new TypeError(`kaya: tr takes the message's key, not ${runtime.describe(key)}`);
  return runtime.tr(
    key,
    Object.entries(args).map(([name, v]) => trArg(name, v)),
  );
}

/** Declare a signal: a render pipe with no read. A number is an F64 on
 * the wire (docs/js-plan.md §4). */
export function signal<T extends string | number | boolean | CivilDate | CivilTime | Color | ImagePhase | Uint8Array>(initial: T): Signal<Widen<T>> {
  const handle = new Signal<Widen<T>>(app()._next("signal"), initial as Widen<T>);
  app()._signals.set(handle.id, handle as Signal<unknown>);
  records().push(wire.tx_create_signal(handle.id, signalValue("a signal", initial)));
  return handle;
}
type Widen<T> = T extends string ? string : T extends number ? number : T extends boolean ? boolean : T extends Uint8Array ? Uint8Array : T;

/** Declare a collection: no argument for a scalar (string) table, a
 * record type for a record one, a list of record types for a sum — one
 * variant per member, in that order. */
export function collection(): Collection<string, Element>;
export function collection<S extends Schema>(type: RecordType<S>): Collection<Fields<S>, Row<S>>;
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function collection<T extends readonly RecordType<any>[]>(types: [...T]): Collection<InstanceOfAny<T>, Cases>;
export function collection(type?: RecordType | readonly RecordType[]): Collection<unknown, unknown> {
  const types = type === undefined ? null : Array.isArray(type) ? [...type] : [type as RecordType];
  const handle = new Collection<unknown, unknown>(app()._next("collection"), types);
  app()._collections.set(handle._id, handle);
  records().push(wire.tx_create_collection(handle._id, handle._variants.map((v) => v.schema)));
  const enclosing = _forCollections[_forCollections.length - 1];
  if (enclosing !== undefined) enclosing._children.push(handle);
  return handle;
}
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type InstanceOfAny<T extends readonly RecordType<any>[]> = { [K in keyof T]: T[K] extends RecordType<infer S> ? Fields<S> : never }[number];

/** THE ROW A STAMPED HANDLER IS ABOUT (docs/js-plan.md §4): its fields
 * read the model's copy and ASSIGN AS A PATCH (`todo.done = checked`).
 * A PROXY, so a misspelled field on assignment is refused BY NAME — a
 * per-field accessor would grow a plain property and patch nothing.
 * `instanceof` narrows a sum's row; a row that has left the collection
 * reads undefined, says `exists === false`, and matches no variant. */
export type RowHandle<E> = (E extends object ? E : { value: E }) & {
  readonly key: Key;
  readonly path: readonly Key[];
  readonly exists: boolean;
  remove(): void;
  update(value: E): void;
  patch(fields: Partial<E>, opts?: PatchOptions<E>): void;
  moveBefore(anchor: Key): void;
  moveAfter(anchor: Key): void;
  moveToEnd(): void;
  moveToFront(): void;
};

function rowHandle(owner: Collection<unknown, unknown>, keys: readonly Key[]): unknown {
  const path = keys.slice(0, -1);
  const key = keys[keys.length - 1]!;
  const bound: BoundCollection<unknown, unknown> = path.length === 0 ? owner : owner.at(...path);
  const current = (): unknown => bound.get(key);
  const value = current();
  const variant = value === undefined ? (owner._variants.length === 1 ? owner._variants[0]! : null) : owner._variantFor(value)[1];
  const scalar = variant !== null && variant.ctor === null;
  const fields = new Set<string>(scalar ? ["value"] : variant === null ? [] : variant.names);
  const named = variant?.ctor?.name ?? (scalar ? "a scalar row" : "a row that has left its collection");
  const methods: Record<string, unknown> = {
    key,
    path,
    get exists(): boolean {
      return current() !== undefined;
    },
    remove: () => bound.remove(key),
    update: (v: unknown) => bound.update(key, v),
    patch: (f: Record<string, unknown>, opts?: PatchOptions<unknown>) => bound.patch(key, f, opts),
    moveBefore: (anchor: Key) => bound.moveBefore(key, anchor),
    moveAfter: (anchor: Key) => bound.moveAfter(key, anchor),
    moveToEnd: () => bound.moveToEnd(key),
    moveToFront: () => bound.moveToFront(key),
  };
  const read = (prop: string): unknown => {
    const now = current();
    if (now === undefined) return undefined;
    return scalar ? now : (now as Record<string, unknown>)[prop];
  };
  const target = Object.create(variant?.ctor?.prototype ?? Object.prototype) as object;
  return new Proxy(target, {
    get(receiver, prop) {
      if (typeof prop === "string") {
        if (fields.has(prop)) return read(prop);
        if (prop in methods) return methods[prop];
        if (prop === "toJSON") return current;
      }
      if (prop === Symbol.for("nodejs.util.inspect.custom")) return () => `RowHandle(${String(key)}) ${JSON.stringify(current())}`;
      return Reflect.get(receiver, prop);
    },
    set(_receiver, prop, v) {
      if (typeof prop === "string" && fields.has(prop)) {
        if (scalar) bound.update(key, v);
        else bound.patch(key, { [prop]: v });
        return true;
      }
      throw new TypeError(
        `kaya: ${named} has no field ${String(prop)} — the fields are ${[...fields].join(", ") || "none"}; ` +
          "a row handle patches fields and moves or removes its row, nothing else",
      );
    },
    has(receiver, prop) {
      return (typeof prop === "string" && (fields.has(prop) || prop in methods)) || Reflect.has(receiver, prop);
    },
    getPrototypeOf() {
      const now = current();
      return now === undefined ? Object.prototype : (owner._variantFor(now)[1].ctor?.prototype ?? Object.prototype);
    },
    ownKeys() {
      return [...fields];
    },
    getOwnPropertyDescriptor(_receiver, prop) {
      if (typeof prop === "string" && fields.has(prop)) return { enumerable: true, configurable: true, writable: true, value: read(prop) };
      return undefined;
    },
  });
}

// ----------------------------------------------------------- vocabularies

export const Align = Object.freeze({
  START: wire.ALIGN_START,
  CENTER: wire.ALIGN_CENTER,
  END: wire.ALIGN_END,
  STRETCH: wire.ALIGN_STRETCH,
  BASELINE: wire.ALIGN_BASELINE,
});
export type AlignValue = (typeof Align)[keyof typeof Align];
export type AlignName = "start" | "center" | "end" | "stretch" | "baseline";
const ALIGN_NAMES: Record<string, number> = Object.fromEntries(Object.entries(Align).map(([k, v]) => [k.toLowerCase(), v]));

/** What a filled container's surface means (docs/tints-plan.md T1). A
 * label takes the tint's standalone colour instead, NONE its untinted text
 * (docs/styling-pass-plan.md Y7); OVERLAY is the platform's panel over
 * media (Y3). The object is also the schema token: a row field of
 * `kaya.Tint` gives each stamped label its own. */
export const Tint = Object.freeze({
  NONE: wire.TINT_NONE,
  ACCENT: wire.TINT_ACCENT,
  SUCCESS: wire.TINT_SUCCESS,
  WARNING: wire.TINT_WARNING,
  CRITICAL: wire.TINT_CRITICAL,
  NEUTRAL: wire.TINT_NEUTRAL,
  OVERLAY: wire.TINT_OVERLAY,
  OVERLAY_FADE: wire.TINT_OVERLAY_FADE,
});
export type TintValue = (typeof Tint)[keyof typeof Tint];
export type TintName = "none" | "accent" | "success" | "warning" | "critical" | "neutral" | "overlay" | "overlay_fade";
export type TintToken = typeof Tint;

/** An image's clip (docs/styling-pass-plan.md Y6): ROUNDED is the
 * platform's own medium corner, CIRCLE the inscribed circle, covering. */
export const Shape = Object.freeze({ RECT: wire.SHAPE_RECT, ROUNDED: wire.SHAPE_ROUNDED, CIRCLE: wire.SHAPE_CIRCLE });
export type ShapeValue = (typeof Shape)[keyof typeof Shape];

/** Where an overlay of a layers container sits in its base's box
 * (docs/layering-plan.md LY3); leading and trailing follow the layout's
 * direction. */
export const Place = Object.freeze({
  TOP_LEADING: wire.PLACE_TOP_LEADING,
  TOP: wire.PLACE_TOP,
  TOP_TRAILING: wire.PLACE_TOP_TRAILING,
  LEADING: wire.PLACE_LEADING,
  CENTER: wire.PLACE_CENTER,
  TRAILING: wire.PLACE_TRAILING,
  BOTTOM_LEADING: wire.PLACE_BOTTOM_LEADING,
  BOTTOM: wire.PLACE_BOTTOM,
  BOTTOM_TRAILING: wire.PLACE_BOTTOM_TRAILING,
});
export type PlaceValue = (typeof Place)[keyof typeof Place];
export type PlaceName = Lowercase<keyof typeof Place>;
function placeValue(place: PlaceValue | PlaceName): number {
  if (typeof place === "number" && Object.values(Place).includes(place)) return place;
  const named = typeof place === "string" ? (Place as Record<string, number>)[place.toUpperCase()] : undefined;
  if (named === undefined) {
    throw new TypeError(`kaya: an overlay's place is one of ${Object.keys(Place).map((k) => k.toLowerCase()).join(", ")}, not ${String(place)} — kaya.Place.BOTTOM_TRAILING`);
  }
  return named;
}
export type ShapeName = "rect" | "rounded" | "circle";
const SHAPE_NAMES: Record<string, number> = Object.fromEntries(Object.entries(Shape).map(([k, v]) => [k.toLowerCase(), v]));
const TINT_NAMES: Record<string, number> = Object.fromEntries(Object.entries(Tint).map(([k, v]) => [k.toLowerCase(), v]));

export const Axis = Object.freeze({ HORIZONTAL: wire.AXIS_HORIZONTAL, VERTICAL: wire.AXIS_VERTICAL });
export type AxisValue = (typeof Axis)[keyof typeof Axis];
export type AxisName = "horizontal" | "vertical";
const AXIS_NAMES: Record<string, number> = Object.fromEntries(Object.entries(Axis).map(([k, v]) => [k.toLowerCase(), v]));

function vocab(table: Record<string, number>, what: string, value: unknown, hint: string): number {
  if (typeof value === "string") {
    const v = table[value];
    if (v === undefined) throw new Error(`kaya: ${what} must be one of ${JSON.stringify(Object.keys(table).sort())}, got ${JSON.stringify(value)}`);
    return v;
  }
  if (typeof value !== "number") throw new TypeError(`kaya: ${what} takes ${hint} or its name, not ${runtime.describe(value)}`);
  if (!Object.values(table).includes(value)) throw new Error(`kaya: ${value} is not a ${what} — the vocabulary is ${JSON.stringify(Object.keys(table).sort())} (${hint})`);
  return value;
}

function axisValue(axis: unknown): number {
  return vocab(AXIS_NAMES, "axis", axis, "kaya.Axis.VERTICAL");
}

function alignValue(align: unknown): number {
  return vocab(ALIGN_NAMES, "align", align, "kaya.Align.CENTER");
}

function tintValue(tint: unknown): number {
  return vocab(TINT_NAMES, "a tint", tint, "kaya.Tint.ACCENT");
}

function shapeValue(shape: unknown): number {
  return vocab(SHAPE_NAMES, "an image's shape", shape, "kaya.Shape.CIRCLE");
}

/** SEMANTIC EMPHASIS, the closed vocabulary (docs/styling-plan.md D4). */
export const Role = Object.freeze({
  DESTRUCTIVE: wire.ROLE_DESTRUCTIVE,
  PROMINENT: wire.ROLE_PROMINENT,
  HEADING: wire.ROLE_HEADING,
  CAPTION: wire.ROLE_CAPTION,
  PLAIN: wire.ROLE_PLAIN,
  SWITCH: wire.ROLE_SWITCH,
  LINK: wire.ROLE_LINK,
  COMPOSER: wire.ROLE_COMPOSER,
  TOGGLE: wire.ROLE_TOGGLE,
});
export type RoleValue = (typeof Role)[keyof typeof Role];
export type RoleName = "destructive" | "prominent" | "heading" | "caption" | "plain" | "switch" | "link" | "composer" | "toggle";
const ROLE_NAMES: Record<string, number> = Object.fromEntries(Object.entries(Role).map(([k, v]) => [k.toLowerCase(), v]));

function roleValue(role: unknown): number {
  return vocab(ROLE_NAMES, "role", role, "kaya.Role.HEADING");
}

/** THE SEMANTIC ICON VOCABULARY (spec enum "symbol"; docs/styling-plan.md
 * D6): an app names a CONCEPT and each backend draws its own glyph. */
export const Symbol_ = Object.freeze({
  ADD: wire.SYMBOL_ADD,
  REMOVE: wire.SYMBOL_REMOVE,
  DELETE: wire.SYMBOL_DELETE,
  EDIT: wire.SYMBOL_EDIT,
  DONE: wire.SYMBOL_DONE,
  CLOSE: wire.SYMBOL_CLOSE,
  SEARCH: wire.SYMBOL_SEARCH,
  SETTINGS: wire.SYMBOL_SETTINGS,
  REFRESH: wire.SYMBOL_REFRESH,
  INFO: wire.SYMBOL_INFO,
  WARNING: wire.SYMBOL_WARNING,
  BACK: wire.SYMBOL_BACK,
  FORWARD: wire.SYMBOL_FORWARD,
  MORE: wire.SYMBOL_MORE,
  COPY: wire.SYMBOL_COPY,
  PASTE: wire.SYMBOL_PASTE,
  STAR: wire.SYMBOL_STAR,
  LOCK: wire.SYMBOL_LOCK,
  PERSON: wire.SYMBOL_PERSON,
  HOME: wire.SYMBOL_HOME,
  EMOJI: wire.SYMBOL_EMOJI,
  SEND: wire.SYMBOL_SEND,
  ATTACH: wire.SYMBOL_ATTACH,
  MIC: wire.SYMBOL_MIC,
  IMAGE_MISSING: wire.SYMBOL_IMAGE_MISSING,
  PLAY: wire.SYMBOL_PLAY,
  PAUSE: wire.SYMBOL_PAUSE,
  NEXT: wire.SYMBOL_NEXT,
  PREVIOUS: wire.SYMBOL_PREVIOUS,
  SHUFFLE: wire.SYMBOL_SHUFFLE,
  REPEAT: wire.SYMBOL_REPEAT,
  REPEAT_ONE: wire.SYMBOL_REPEAT_ONE,
  VOLUME: wire.SYMBOL_VOLUME,
  QUEUE: wire.SYMBOL_QUEUE,
  FAVORITE: wire.SYMBOL_FAVORITE,
  MUTED: wire.SYMBOL_MUTED,
  BOLD: wire.SYMBOL_BOLD,
  ITALIC: wire.SYMBOL_ITALIC,
  UNDERLINE: wire.SYMBOL_UNDERLINE,
  STRIKETHROUGH: wire.SYMBOL_STRIKETHROUGH,
  SAVE: wire.SYMBOL_SAVE,
  PHONE: wire.SYMBOL_PHONE,
  VIDEO: wire.SYMBOL_VIDEO,
  MIC_OFF: wire.SYMBOL_MIC_OFF,
  VIDEO_OFF: wire.SYMBOL_VIDEO_OFF,
  HANG_UP: wire.SYMBOL_HANG_UP,
  MARK_UNREAD: wire.SYMBOL_MARK_UNREAD,
  ARCHIVE: wire.SYMBOL_ARCHIVE,
});
// `Symbol` is JS's own; the vocabulary exports under kaya's usual name
// through this alias, so `kaya.Symbol.COPY` reads like every other binding.
export { Symbol_ as Symbol };
export type SymbolValue = (typeof Symbol_)[keyof typeof Symbol_];
export type SymbolToken = typeof Symbol_;
export type SymbolName = Lowercase<keyof typeof Symbol_>;
const SYMBOL_NAMES: Record<string, number> = Object.fromEntries(Object.entries(Symbol_).map(([k, v]) => [k.toLowerCase(), v]));

function symbolValue(symbol: unknown): number {
  return vocab(SYMBOL_NAMES, "symbol", symbol, "kaya.Symbol.COPY");
}

/** A constructor's symbol in either zone: a constant, or in a template a row's
 * kaya.Symbol field (docs/media-player-plan.md M16 (21)). */
function setSymbol(handle: Widget, symbol: SymbolValue | SymbolName | FieldRef): void {
  if (symbol instanceof FieldRef) {
    if (_tplDepth === 0) {
      throw new TypeError("kaya: a symbol bound to a row's field is template-only — live, pass kaya.Symbol.PLAY and set another with symbol()");
    }
    pickerField("a symbol", symbol, Symbol_, "kaya.Symbol");
    records().push(wire.tx_bind_symbol_element(handle.id, symbol._level(), symbol._index));
    return;
  }
  records().push(wire.tx_set_symbol(handle.id, symbolValue(symbol)));
}

/** How a window presents its sections. The table is keyed BY THE UNION,
 * so a name added to one without the other does not compile. */
export type SectionsPresentationName = "auto" | "bar" | "sidebar";
const SECTIONS_PRESENTATION_NAMES: Record<SectionsPresentationName, number> = {
  auto: wire.SECTIONS_PRESENTATION_AUTO,
  bar: wire.SECTIONS_PRESENTATION_BAR,
  sidebar: wire.SECTIONS_PRESENTATION_SIDEBAR,
};

function sectionsPresentationValue(value: unknown): number {
  return vocab(SECTIONS_PRESENTATION_NAMES, "sectionsPresentation", value, '"sidebar"');
}

/** Where a window's shared region sits beside its documents
 * (docs/doctabs-plan.md §1.7). */
export type RegionEdgeName = "leading" | "trailing" | "bottom";
const REGION_EDGE_NAMES: Record<RegionEdgeName, number> = {
  leading: wire.REGION_EDGE_LEADING,
  trailing: wire.REGION_EDGE_TRAILING,
  bottom: wire.REGION_EDGE_BOTTOM,
};

/** The app's own light/dark choice (docs/tasks-s2b-plan.md R1-R3). */
export type AppearanceName = "system" | "light" | "dark";
const APPEARANCE_NAMES: Record<AppearanceName, number> = {
  system: wire.APPEARANCE_SYSTEM,
  light: wire.APPEARANCE_LIGHT,
  dark: wire.APPEARANCE_DARK,
};

function appearanceValue(value: unknown): number {
  return vocab(APPEARANCE_NAMES, "appearance", value, '"system"');
}

/** The height the phones open a sheet at (docs/sheet-plan.md §1.4); the
 * desktops have nothing to say and ignore it. */
export type DetentName = "medium" | "large";
const DETENT_NAMES: Record<DetentName, number> = {
  medium: wire.DETENT_MEDIUM,
  large: wire.DETENT_LARGE,
};

function detentValue(value: unknown): number {
  return vocab(DETENT_NAMES, "detent", value, '"medium"');
}

/** The menu item's standard-command vocabulary (crates/kaya/src/scene.rs
 * MENU_ROLES, tools/check-roles.py) — a string on the wire, with no
 * numeric encoding to pair it with. */
export type MenuRole = "settings" | "cut" | "copy" | "paste" | "undo" | "redo";
const MENU_ROLES: ReadonlySet<MenuRole> = new Set<MenuRole>(["settings", "cut", "copy", "paste", "undo", "redo"]);

function menuRoleValue(role: unknown): string {
  if (typeof role !== "string" || !MENU_ROLES.has(role as MenuRole)) {
    throw new Error(`kaya: role must be one of ${JSON.stringify([...MENU_ROLES].sort())}, got ${JSON.stringify(role)}`);
  }
  return role;
}

// -------------------------------------------------------------- widgets

export type GrowOption = { grow?: number };
/** A container's inset: one value for all four sides, or `[vertical,
 * horizontal]`, CSS padding's two-value form (docs/styling-plan.md D3). */
export type Inset = number | readonly [number, number];

function setInset(handle: Handle, pad: Inset): void {
  if (typeof pad === "number") {
    records().push(wire.tx_set_inset(handle.id, Number(pad)));
    return;
  }
  records().push(wire.tx_set_inset(handle.id, Number(pad[0])));
  records().push(wire.tx_set_inset_x(handle.id, Number(pad[1])));
}
export type ContainerOptions = GrowOption & {
  spacing?: number;
  align?: AlignValue | AlignName;
  inset?: Inset;
  filled?: TintValue | TintName;
};

function setLayout(handle: Handle, opts: ContainerOptions): void {
  if (opts.grow !== undefined) records().push(wire.tx_set_grow(handle.id, Number(opts.grow)));
  if (opts.spacing !== undefined) records().push(wire.tx_set_spacing(handle.id, Number(opts.spacing)));
  if (opts.align !== undefined) records().push(wire.tx_set_align(handle.id, alignValue(opts.align)));
  if (opts.inset !== undefined) {
    const [vertical, horizontal] = typeof opts.inset === "number" ? [opts.inset, undefined] : opts.inset;
    records().push(wire.tx_set_inset(handle.id, Number(vertical)));
    if (horizontal !== undefined) records().push(wire.tx_set_inset_x(handle.id, Number(horizontal)));
  }
  if (opts.filled !== undefined) records().push(wire.tx_set_filled(handle.id, tintValue(opts.filled)));
}

/** A row's or column's ground, activation and selected surface
 * (docs/styling-pass-plan.md Y2-Y4): `groundGradient` fades from a colour,
 * clamped by the core, into the window's ground; `groundImage` covers the
 * container with a picture, text over which sits in a row filled
 * "overlay"; `onActivate` makes the whole container take a click (a
 * stamped copy's handler getting its row), `onSelect` hears the user's pick
 * of it, and `selected` then wears the platform's selected surface. */
export type SkinOptions = {
  /** A fill in the app's own colour, kaya choosing the text colour on it
   * (docs/looks-plan.md §3.2): a constant, a Signal or the row's Color field. */
  filledColor?: Color | Signal<Color> | FieldRef;
  groundGradient?: Color | Signal<Color> | FieldRef;
  groundImage?: ImageSource;
  selected?: boolean | Signal<boolean> | FieldRef;
  onActivate?: Handler;
  onSelect?: Handler;
};

function setSkin(handle: Handle, opts: SkinOptions): void {
  const fill = opts.filledColor;
  if (fill !== undefined) {
    records().push(wire.tx_set_filled(handle.id, wire.TINT_COLOR));
    if (fill instanceof Signal) records().push(wire.tx_bind_color(handle.id, fill.id));
    else if (fill instanceof FieldRef) {
      pickerField("a colour fill", fill, Color, "kaya.Color");
      records().push(wire.tx_bind_color_element(handle.id, fill._level(), fill._index));
    } else if (fill instanceof Color) records().push(wire.tx_set_color(handle.id, fill.r, fill.g, fill.b, fill.a));
    else throw new TypeError(`kaya: a colour fill takes a kaya.Color, a Signal or a Color field, not ${runtime.describe(fill)}`);
  }
  const color = opts.groundGradient;
  if (color !== undefined) {
    records().push(wire.tx_set_ground(handle.id, wire.GROUND_GRADIENT));
    if (color instanceof Signal) records().push(wire.tx_bind_color(handle.id, color.id));
    else if (color instanceof FieldRef) {
      pickerField("a gradient ground", color, Color, "kaya.Color");
      records().push(wire.tx_bind_color_element(handle.id, color._level(), color._index));
    } else if (color instanceof Color) records().push(wire.tx_set_color(handle.id, color.r, color.g, color.b, color.a));
    else throw new TypeError(`kaya: a gradient ground takes a kaya.Color (kaya.imageDominant's answer), a Signal or a Color field, not ${runtime.describe(color)}`);
  }
  const picture = opts.groundImage;
  if (picture !== undefined) {
    records().push(wire.tx_set_ground(handle.id, wire.GROUND_IMAGE));
    records().push(sourceRecord("an image ground", handle, picture));
  }
  if (opts.onActivate !== undefined) {
    records().push(wire.tx_set_activatable(handle.id, true));
    app()._register(handle, wire.OCC_ACTIVATED, opts.onActivate);
  }
  if (opts.onSelect !== undefined) {
    records().push(wire.tx_set_activatable(handle.id, true));
    app()._register(handle, wire.OCC_SELECTION_CHANGED, opts.onSelect);
  }
  const on = opts.selected;
  if (on !== undefined) {
    if (on instanceof Signal) records().push(wire.tx_bind_selected(handle.id, on.id));
    else if (on instanceof FieldRef) records().push(wire.tx_bind_selected_element(handle.id, on._level(), on._index));
    else if (typeof on === "boolean") records().push(wire.tx_set_selected(handle.id, on));
    else throw new TypeError(`kaya: selected takes a boolean, a Signal or one of the row's fields, not ${runtime.describe(on)}`);
  }
}

function sourceRecord(what: string, handle: Handle, source: ImageSource): Uint8Array {
  if (source instanceof Signal) return wire.tx_bind_source(handle.id, source.id);
  if (source instanceof FieldRef) return wire.tx_bind_source_element(handle.id, source._level(), source._index);
  if (source instanceof Asset || source instanceof Uint8Array) return wire.tx_set_source(handle.id, blobOf(source));
  throw new TypeError(
    `kaya: ${what} takes encoded bytes, an asset the app's build shipped (kaya.asset('icons/...')), a Signal or an element field, not ${runtime.describe(source)} — text belongs on kaya.label`,
  );
}

/** The dominant colour of encoded image bytes, the usual colour of a
 * gradient ground (docs/styling-pass-plan.md Y2): the core's one
 * quantizer, so every binding answers the same colour for the same art.
 * null when the bytes do not decode. */
export function imageDominant(bytes: Uint8Array | Asset): Color | null {
  const rgb = runtime.imageDominant(bytes instanceof Asset ? bytes.bytes() : bytes);
  return rgb === null ? null : new Color((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
}

/** One of a picture's main colours and the fraction of the picture it
 * stands for (docs/media-player-plan.md M15). */
export type PaletteColor = { readonly color: Color; readonly share: number };

/** The main colours of encoded image bytes, at most `n` (and at most 16),
 * largest share first: the core's one quantizer, so every binding answers
 * the same palette for the same art. null when the bytes do not decode. */
export function imagePalette(bytes: Uint8Array | Asset, n: number): PaletteColor[] | null {
  if (!Number.isInteger(n)) throw new TypeError(`kaya: imagePalette's n is an integer, not ${runtime.describe(n)}`);
  const found = runtime.imagePalette(bytes instanceof Asset ? bytes.bytes() : bytes, Math.max(0, n));
  return found === null ? null : found.map(([rgb, share]) => ({ color: new Color((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff), share }));
}

function setGrow(handle: Handle, opts: GrowOption): void {
  if (opts.grow !== undefined) records().push(wire.tx_set_grow(handle.id, Number(opts.grow)));
}

/** A scroll viewport parenting EXACTLY ONE child. Give it `grow` so the
 * enclosing track CONSTRAINS it. */
export type ScrollOptions = GrowOption & {
  /** Keep the end in view while the content grows, until the user scrolls
   * away (docs/follow-end-plan.md). */
  followsEnd?: boolean;
  /** The direction it scrolls, vertical unless set (docs/hscroll-plan.md). */
  axis?: AxisValue | AxisName;
};

export function scroll<T = void>(optsOrBody?: ScrollOptions | ((scroll: Widget) => T), body?: (scroll: Widget) => T): T {
  const [opts, run] = optsAndOptionalBody<ScrollOptions, Widget, T>(optsOrBody, body);
  const handle = widget(wire.KIND_SCROLL);
  setGrow(handle, opts);
  if (opts.axis !== undefined) handle.axis(opts.axis);
  if (opts.followsEnd) records().push(wire.tx_set_follows_end(handle.id, true));
  return new Container(handle).run(run);
}

export type GridOptions = ContainerOptions & { columnsWhen?: [SizeClass, number] };

export type DockOptions = { window?: number; player?: Player };

/** A grid container laying its children out row-major into `columns`
 * columns, each at its NATURAL width, aligned across rows. `columnsWhen`
 * is a `[size class, count]` pair laying it out in that many columns
 * while the window's size class is the named one — a core-evaluated
 * breakpoint (docs/adaptive-layout-plan.md D6.2). */
export function grid<T = void>(columns: number, optsOrBody?: GridOptions | ((grid: Widget) => T), body?: (grid: Widget) => T): T {
  const [opts, run] = optsAndOptionalBody<GridOptions, Widget, T>(optsOrBody, body);
  const handle = widget(wire.KIND_GRID);
  records().push(wire.tx_set_columns(handle.id, Number(columns)));
  if (opts.columnsWhen !== undefined) {
    const pair = opts.columnsWhen;
    if (!Array.isArray(pair) || pair.length !== 2 || pair[0] !== COMPACT || !Number.isInteger(pair[1])) {
      throw new TypeError(
        `kaya: columnsWhen takes a [size class, count] pair — kaya.COMPACT is the only class today — not ${runtime.describe(opts.columnsWhen)} (docs/adaptive-layout-plan.md D6.2)`,
      );
    }
    if (_tplDepth > 0) {
      throw new TypeError("kaya: columnsWhen is live-only — a breakpoint's setters name live widgets, and a template grid is a blueprint stamped per entry (docs/adaptive-layout-plan.md D6.2)");
    }
    records().push(wire.tx_create_breakpoint(0, new I64(wire.SIZE_CLASS_COMPACT), 1, [new I64(handle.id), new I64(wire.PROP_COLUMNS), Number(pair[1])]));
  }
  setLayout(handle, opts);
  return new Container(handle).run(run);
}

export type LabeledOptions = GrowOption & { spacing?: number; inset?: Inset };

/** A LABELLED ROW (docs/forms-plan.md): `label` names the one control the
 * body declares, with an optional trailing button after it. A column of
 * nothing but these renders as the platform's form. The label is a
 * constant, a Signal, or — in a template — the enclosing For's element or
 * one of its fields. */
export function labeled<T = void>(label: string | Bindable, optsOrBody?: LabeledOptions | ((labeled: Widget) => T), body?: (labeled: Widget) => T): T {
  const [opts, run] = optsAndOptionalBody<LabeledOptions, Widget, T>(optsOrBody, body);
  const handle = widget(wire.KIND_LABELED);
  setLayout(handle, opts);
  return new Container(handle).run((container) => {
    if (typeof label === "string") labelOf(label);
    else labelOf({ bind: label });
    return run !== undefined ? run(container) : (undefined as T);
  });
}

export type ExpanderOptions = Omit<ContainerOptions, "filled"> & {
  summary?: Bindable | string;
  expanded?: boolean | Signal<boolean> | FieldRef;
  symbol?: SymbolValue | SymbolName | FieldRef;
  onToggle?: Handler;
};

/** An EXPANDER (docs/expander-plan.md): `text` is the header the user
 * activates, the body everything it declares, laid out as a column and
 * kept alive while collapsed. The user's toggle reaches onToggle(on) —
 * fn(row, on) for a stamped copy, whose `expanded` must be one of the
 * row's Bool fields, written back by the handler (K10). */
export function expander<T = void>(text: string | Bindable, optsOrBody?: ExpanderOptions | ((expander: Widget) => T), body?: (expander: Widget) => T): T {
  const [opts, run] = optsAndOptionalBody<ExpanderOptions, Widget, T>(optsOrBody, body);
  const handle = widget(wire.KIND_EXPANDER);
  records().push(propSource("expander text", handle, text, wire.tx_set_text, wire.tx_bind_text, wire.tx_bind_text_element));
  if (opts.summary !== undefined) handle.summary(opts.summary);
  if (opts.expanded !== undefined) handle.expanded(opts.expanded);
  if (opts.symbol !== undefined) setSymbol(handle, opts.symbol);
  if (opts.onToggle !== undefined) app()._register(handle, wire.OCC_TOGGLED, opts.onToggle);
  setLayout(handle, opts);
  return new Container(handle).run(run);
}

/** Append to a live container built earlier, typically from a handler:
 * everything declared in `body` joins `container` after its existing
 * children, the other bindings' add_child (docs/media-player-plan.md M16). */
export function within<T = void>(container: Widget, body: (container: Widget) => T): T {
  if (!(container instanceof Widget) || container.isNode) {
    throw new Error("kaya: within() takes a live container — a template's children are declared inside its own body");
  }
  if (_tplDepth > 0) {
    throw new Error(
      "kaya: within() inside a template body would add live children to a blueprint — declare the template's children in its own body",
    );
  }
  _parents.push(container.id);
  try {
    return body(container);
  } finally {
    _parents.pop();
  }
}

/** A spacer: PURE SUGAR for an empty grown column. */
export function spacer(opts: GrowOption = {}): Widget {
  const handle = widget(wire.KIND_COLUMN);
  records().push(wire.tx_set_grow(handle.id, Number(opts.grow ?? 1)));
  return handle;
}

export type ColumnOptions = ContainerOptions & SkinOptions;

/** A column container: parents everything declared inside its body. */
export function column<T = void>(optsOrBody?: ColumnOptions | ((column: Widget) => T), body?: (column: Widget) => T): T {
  const [opts, run] = optsAndOptionalBody<ColumnOptions, Widget, T>(optsOrBody, body);
  const handle = widget(wire.KIND_COLUMN);
  setLayout(handle, opts);
  setSkin(handle, opts);
  return new Container(handle).run(run);
}

export type LayersOptions = GrowOption & { inset?: Inset };

/** LAYERS (docs/layering-plan.md): the body's first child is the base, laid
 * out as it would be alone in this container's place; every later child is
 * drawn over it, placed in the base's box by `.place(...)` at this
 * container's inset, and takes every tap in its own box. */
export function layers<T = void>(optsOrBody?: LayersOptions | ((layers: Widget) => T), body?: (layers: Widget) => T): T {
  const [opts, run] = optsAndOptionalBody<LayersOptions, Widget, T>(optsOrBody, body);
  const handle = widget(wire.KIND_LAYERS);
  setLayout(handle, opts);
  return new Container(handle).run(run);
}

export type RowOptions = ContainerOptions & SkinOptions & { stackWhen?: SizeClass; role?: RoleValue | RoleName };

/** A row container: column turned sideways. `stackWhen` stacks the
 * children vertically while the window's SIZE CLASS is the named one —
 * kaya.COMPACT — a core-evaluated breakpoint (docs/adaptive-layout-plan.md D3). */
export function row<T = void>(optsOrBody?: RowOptions | ((row: Widget) => T), body?: (row: Widget) => T): T {
  const [opts, run] = optsAndOptionalBody<RowOptions, Widget, T>(optsOrBody, body);
  const handle = widget(wire.KIND_ROW);
  if (opts.stackWhen !== undefined) {
    if (opts.stackWhen !== COMPACT) {
      throw new TypeError(
        `kaya: stackWhen takes a size class — kaya.COMPACT is the only class today — not ${runtime.describe(opts.stackWhen)}. The raw-width breakpoint is gone; kaya owns the numbers (docs/adaptive-layout-plan.md D3)`,
      );
    }
    if (_tplDepth > 0) {
      throw new TypeError("kaya: stackWhen is live-only — a breakpoint's setters name live widgets, and a template row is a blueprint stamped per entry (docs/adaptive-layout-plan.md D3)");
    }
    records().push(wire.tx_create_breakpoint(0, new I64(wire.SIZE_CLASS_COMPACT), 1, [new I64(handle.id), new I64(wire.PROP_AXIS), new I64(wire.AXIS_VERTICAL)]));
  }
  setLayout(handle, opts);
  setSkin(handle, opts);
  if (opts.role !== undefined) records().push(wire.tx_set_role(handle.id, roleValue(opts.role)));
  return new Container(handle).run(run);
}

function optsAndOptionalBody<O extends object, A = void, T = void>(optsOrBody: O | ((a: A) => T) | undefined, body: ((a: A) => T) | undefined): [O, ((a: A) => T) | undefined] {
  if (typeof optsOrBody === "function") return [{} as O, optsOrBody];
  return [optsOrBody ?? ({} as O), body];
}

/** A text source: a constant string, or `{bind}` for one the row supplies. */
function textOrOpts<O extends object>(textOrOpts: string | O | undefined, opts: O | undefined): [string | undefined, O] {
  if (typeof textOrOpts === "string") return [textOrOpts, opts ?? ({} as O)];
  return [undefined, textOrOpts ?? opts ?? ({} as O)];
}

function bindText(what: string, handle: Handle, bind: unknown): void {
  if (bind instanceof Signal) records().push(wire.tx_bind_text(handle.id, bind.id));
  else if (bind instanceof Element) records().push(wire.tx_bind_text_element(handle.id, bind._level()));
  else if (bind instanceof FieldRef) records().push(wire.tx_bind_text_element(handle.id, bind._level(), bind._index));
  else {
    throw new TypeError(
      `kaya: ${what} bind takes a Signal, the enclosing For's element, or one of its fields (row.title), not ${runtime.describe(bind)} — inside a case arm project the field: kaya.${what}({bind: note.text})`,
    );
  }
}

export type ButtonOptions = GrowOption & { bind?: Bindable; onClick?: Handler; symbol?: SymbolValue | SymbolName | FieldRef; titled?: boolean };

/** A button: a constant caption, or `{bind}` for one the row supplies —
 * template-only, as in all eight other bindings (docs/tpl-props-plan.md F5). */
export function button(text: string, opts?: ButtonOptions): Widget;
export function button(opts: ButtonOptions): Widget;
export function button(a: string | ButtonOptions, b?: ButtonOptions): Widget {
  const [text, opts] = textOrOpts(a, b);
  const handle = widget(wire.KIND_BUTTON);
  if (text !== undefined) records().push(wire.tx_set_text(handle.id, textValue("button text", text)));
  if (opts.bind !== undefined) {
    if (_tplDepth === 0) {
      throw new TypeError(
        "kaya: button bind is template-only — a live button's caption is a constant in all eight bindings (docs/tpl-props-plan.md F5). Bind inside a For; live, pass the text.",
      );
    }
    bindText("button", handle, opts.bind);
  }
  if (opts.symbol !== undefined) setSymbol(handle, opts.symbol);
  if (opts.titled) records().push(wire.tx_set_titled(handle.id, true));
  if (opts.onClick !== undefined) app()._register(handle, wire.OCC_BUTTON_CLICKED, opts.onClick);
  setGrow(handle, opts);
  return handle;
}

export type CheckboxOptions = GrowOption & { checked?: boolean | Signal<boolean> | FieldRef; onToggle?: Handler };

/** A labeled on/off box. The box owns its checked bit: onToggle receives
 * the new state (template copies get the stamped keys first). */
export function checkbox(text: string, opts?: CheckboxOptions): Widget;
export function checkbox(opts: CheckboxOptions): Widget;
export function checkbox(a: string | CheckboxOptions, b?: CheckboxOptions): Widget {
  const [text, opts] = textOrOpts(a, b);
  const handle = widget(wire.KIND_CHECKBOX);
  if (text !== undefined) records().push(wire.tx_set_text(handle.id, textValue("checkbox text", text)));
  if (opts.checked !== undefined) {
    if (opts.checked instanceof Signal) records().push(wire.tx_bind_checked(handle.id, opts.checked.id));
    else if (opts.checked instanceof FieldRef) records().push(wire.tx_bind_checked_element(handle.id, opts.checked._level(), opts.checked._index));
    else records().push(wire.tx_set_checked(handle.id, opts.checked));
  }
  if (opts.onToggle !== undefined) app()._register(handle, wire.OCC_TOGGLED, opts.onToggle);
  setGrow(handle, opts);
  return handle;
}

export type ProgressOptions = GrowOption & { value?: number | Signal<number> | FieldRef; indeterminate?: boolean };

/** A progress bar: display-only. `value` is the determinate fraction
 * (0..=1); `indeterminate` switches to the platform's activity mode. */
export function progress(opts: ProgressOptions = {}): Widget {
  const handle = widget(wire.KIND_PROGRESS);
  if (opts.value !== undefined) {
    if (opts.value instanceof Signal) records().push(wire.tx_bind_value(handle.id, opts.value.id));
    else if (opts.value instanceof FieldRef) records().push(wire.tx_bind_value_element(handle.id, opts.value._level(), opts.value._index));
    else records().push(wire.tx_set_value(handle.id, Number(opts.value)));
  }
  if (opts.indeterminate !== undefined) records().push(wire.tx_set_indeterminate(handle.id, Boolean(opts.indeterminate)));
  setGrow(handle, opts);
  return handle;
}

export type ChoiceOptions = GrowOption & { selected?: number | Signal<number> | FieldRef; onSelect?: Handler };

function choice(kind: number, options: readonly string[], opts: ChoiceOptions, symbols?: readonly (SymbolValue | SymbolName)[]): Widget {
  const handle = widget(kind);
  new Container(handle).run(() => {
    options.forEach((text, i) => {
      const child = label(text);
      if (symbols !== undefined) records().push(wire.tx_set_symbol(child.id, symbolValue(symbols[i]!)));
    });
  });
  const selected = opts.selected ?? 0;
  if (selected instanceof Signal) records().push(wire.tx_bind_value(handle.id, selected.id));
  else if (selected instanceof FieldRef) records().push(wire.tx_bind_value_element(handle.id, selected._level(), selected._index));
  else records().push(wire.tx_set_value(handle.id, Number(selected)));
  const onSelect = opts.onSelect;
  if (onSelect !== undefined) {
    app()._register(handle, wire.OCC_VALUE_CHANGED, (...args: unknown[]) => onSelect(...args.slice(0, -1), Math.trunc(args[args.length - 1] as number)));
  }
  setGrow(handle, opts);
  return handle;
}

/** A dropdown select over fixed options. UNCONTROLLED: the widget owns
 * its selection and reports each USER pick to onSelect (a 0-based index). */
export function select(options: readonly string[], opts: ChoiceOptions = {}): Widget {
  return choice(wire.KIND_SELECT, options, opts);
}

/** A radio group over fixed options — the choice contract inline. */
export function radio(options: readonly string[], opts: ChoiceOptions = {}): Widget {
  return choice(wire.KIND_RADIO, options, opts);
}

/** A segmented control — the choice contract as a strip
 * (docs/segmented-plan.md). */
export function segmented(segments: readonly string[], opts: ChoiceOptions = {}): Widget {
  return choice(wire.KIND_SEGMENTED, segments, opts);
}

/** A segmented control whose segments draw the platform's glyph for each
 * symbol, each name kept as its accessible name and tooltip
 * (docs/segmented-plan.md G3). */
export function segmentedSymbols(segments: readonly (readonly [string, SymbolValue | SymbolName])[], opts: ChoiceOptions = {}): Widget {
  return choice(wire.KIND_SEGMENTED, segments.map(([name]) => name), opts, segments.map(([, symbol]) => symbol));
}

export type SliderOptions = GrowOption & { value?: number | Signal<number> | FieldRef; min?: number; max?: number; step?: number; tickSpacing?: number; onChange?: Handler; onCommit?: Handler; axis?: AxisValue | AxisName };

/** A slider over a numeric range. UNCONTROLLED: the widget owns its
 * position and reports each change to onChange and each settled gesture
 * to onCommit. `min`/`max` default to 0..1; `step` is the granularity the
 * thumb rests on and `tickSpacing` the distance between drawn ticks, in
 * value units (docs/slider-plan.md S1, S5). */
export function slider(opts: SliderOptions = {}): Widget {
  const handle = widget(wire.KIND_SLIDER);
  if (opts.min !== undefined) records().push(wire.tx_set_min(handle.id, Number(opts.min)));
  if (opts.max !== undefined) records().push(wire.tx_set_max(handle.id, Number(opts.max)));
  if (opts.step !== undefined) records().push(wire.tx_set_step(handle.id, Number(opts.step)));
  if (opts.tickSpacing !== undefined) records().push(wire.tx_set_tick_spacing(handle.id, Number(opts.tickSpacing)));
  if (opts.value !== undefined) {
    if (opts.value instanceof Signal) records().push(wire.tx_bind_value(handle.id, opts.value.id));
    else if (opts.value instanceof FieldRef) records().push(wire.tx_bind_value_element(handle.id, opts.value._level(), opts.value._index));
    else records().push(wire.tx_set_value(handle.id, Number(opts.value)));
  }
  if (opts.onChange !== undefined) app()._register(handle, wire.OCC_VALUE_CHANGED, opts.onChange);
  if (opts.onCommit !== undefined) app()._register(handle, wire.OCC_VALUE_COMMITTED, opts.onCommit);
  if (opts.axis !== undefined) records().push(wire.tx_set_axis(handle.id, axisValue(opts.axis)));
  setGrow(handle, opts);
  return handle;
}

export type RangeOptions = GrowOption & { low: number | Signal<number> | FieldRef; high: number | Signal<number> | FieldRef; min?: number; max?: number; step?: number; tickSpacing?: number; minGap?: number; lowLabel?: Bindable | string; highLabel?: Bindable | string; onChange?: Handler; onCommit?: Handler };

function thumbSource(handle: Widget, value: unknown, what: string, set: (id: number, v: number) => Uint8Array, bind: (id: number, signal: number) => Uint8Array, element: (id: number, level: number, field: number) => Uint8Array): Uint8Array {
  if (value instanceof Signal) return bind(handle.id, value.id);
  if (value instanceof FieldRef) return element(handle.id, value._level(), value._index);
  if (typeof value !== "number") throw new TypeError(`kaya: a range's ${what} is a number, a signal or a number field, not ${runtime.describe(value)}`);
  return set(handle.id, value);
}

/** A range: two thumbs over min..max (docs/range-plan.md). Each move is one
 * onChange and each settled gesture one onCommit, both handed (low, high),
 * template copies getting the row first; an app write never echoes. */
export function range(opts: RangeOptions): Widget {
  const handle = widget(wire.KIND_RANGE);
  if (opts.min !== undefined) records().push(wire.tx_set_min(handle.id, Number(opts.min)));
  if (opts.max !== undefined) records().push(wire.tx_set_max(handle.id, Number(opts.max)));
  if (opts.step !== undefined) records().push(wire.tx_set_step(handle.id, Number(opts.step)));
  if (opts.tickSpacing !== undefined) records().push(wire.tx_set_tick_spacing(handle.id, Number(opts.tickSpacing)));
  if (opts.minGap !== undefined) records().push(wire.tx_set_min_gap(handle.id, Number(opts.minGap)));
  if (opts.lowLabel !== undefined) records().push(propSource("lowLabel", handle, opts.lowLabel, wire.tx_set_low_label, wire.tx_bind_low_label, wire.tx_bind_low_label_element));
  if (opts.highLabel !== undefined) records().push(propSource("highLabel", handle, opts.highLabel, wire.tx_set_high_label, wire.tx_bind_high_label, wire.tx_bind_high_label_element));
  records().push(thumbSource(handle, opts.low, "low", wire.tx_set_low, wire.tx_bind_low, wire.tx_bind_low_element));
  records().push(thumbSource(handle, opts.high, "high", wire.tx_set_high, wire.tx_bind_high, wire.tx_bind_high_element));
  if (opts.onChange !== undefined) app()._register(handle, wire.OCC_RANGE_CHANGED, opts.onChange);
  if (opts.onCommit !== undefined) app()._register(handle, wire.OCC_RANGE_COMMITTED, opts.onCommit);
  setGrow(handle, opts);
  return handle;
}

export type NumberFieldOptions = GrowOption & { format?: NumberFormat; value?: number | Signal<number> | FieldRef; min?: number; max?: number; step?: number; onCommit?: Handler };

/** A number field (docs/number-field-plan.md): typed text committed on
 * Return, focus loss or a step, each commit one onCommit, template copies
 * getting the row first. An app write never echoes. */
export function numberField(opts: NumberFieldOptions = {}): Widget {
  const handle = widget(wire.KIND_NUMBER_FIELD);
  if (opts.format !== undefined) handle.numberFormat(opts.format);
  if (opts.min !== undefined) records().push(wire.tx_set_min(handle.id, Number(opts.min)));
  if (opts.max !== undefined) records().push(wire.tx_set_max(handle.id, Number(opts.max)));
  if (opts.step !== undefined) records().push(wire.tx_set_step(handle.id, Number(opts.step)));
  if (opts.value !== undefined) {
    if (opts.value instanceof Signal) records().push(wire.tx_bind_value(handle.id, opts.value.id));
    else if (opts.value instanceof FieldRef) records().push(wire.tx_bind_value_element(handle.id, opts.value._level(), opts.value._index));
    else records().push(wire.tx_set_value(handle.id, Number(opts.value)));
  }
  if (opts.onCommit !== undefined) app()._register(handle, wire.OCC_VALUE_COMMITTED, opts.onCommit);
  setGrow(handle, opts);
  return handle;
}

export type DatePickerOptions = GrowOption & { value?: CivilDate | Signal<CivilDate> | FieldRef; min?: CivilDate; max?: CivilDate; onChange?: Handler };

function pickerField(what: string, ref: FieldRef, want: Token, wanted: string): void {
  if (ref._token !== want) throw new TypeError(`kaya: ${what} binds a ${wanted} field`);
}

/** A date picker over civil dates — the compact field that opens the
 * platform's calendar (docs/datetime-plan.md). UNCONTROLLED: the control
 * owns its value and reports each COMMITTED pick to onChange, template
 * copies getting the row first. `min`/`max` are the inclusive range; a
 * pick past a bound lands on the bound. */
export function datePicker(opts: DatePickerOptions = {}): Widget {
  const handle = widget(wire.KIND_DATE_PICKER);
  if (opts.min !== undefined) records().push(wire.tx_set_min_date(handle.id, ...dateParts("min_date", opts.min)));
  if (opts.max !== undefined) records().push(wire.tx_set_max_date(handle.id, ...dateParts("max_date", opts.max)));
  if (opts.value !== undefined) {
    if (opts.value instanceof Signal) records().push(wire.tx_bind_date(handle.id, opts.value.id));
    else if (opts.value instanceof FieldRef) {
      pickerField("a date picker", opts.value, CivilDate, "kaya.CivilDate");
      records().push(wire.tx_bind_date_element(handle.id, opts.value._level(), opts.value._index));
    } else records().push(wire.tx_set_date(handle.id, ...dateParts("a date picker's value", opts.value)));
  }
  const onChange = opts.onChange;
  if (onChange !== undefined) {
    app()._register(handle, wire.OCC_DATE_CHANGED, (...args: unknown[]) => onChange(...args.slice(0, -1), civilDate(args[args.length - 1] as number)));
  }
  setGrow(handle, opts);
  return handle;
}

export type ColorPickerOptions = GrowOption & { color?: Color | Signal<Color> | FieldRef; alpha?: boolean; onColor?: Handler };

/** A colour picker (docs/color-picker-plan.md): the platform's swatch,
 * opening its own colour surface. Each SETTLED choice is one onColor,
 * template copies getting the row first; an app write never echoes.
 * `alpha: true` lets the user choose translucency. */
export function colorPicker(opts: ColorPickerOptions = {}): Widget {
  const handle = widget(wire.KIND_COLOR_PICKER);
  if (opts.alpha !== undefined) records().push(wire.tx_set_alpha(handle.id, Boolean(opts.alpha)));
  const color = opts.color;
  if (color !== undefined) {
    if (color instanceof Signal) records().push(wire.tx_bind_color(handle.id, color.id));
    else if (color instanceof FieldRef) {
      pickerField("a colour picker", color, Color, "kaya.Color");
      records().push(wire.tx_bind_color_element(handle.id, color._level(), color._index));
    } else if (color instanceof Color) records().push(wire.tx_set_color(handle.id, color.r, color.g, color.b, color.a));
    else throw new TypeError(`kaya: a colour picker's color is a kaya.Color, a signal or a Color field, not ${runtime.describe(color)}`);
  }
  const onColor = opts.onColor;
  if (onColor !== undefined) {
    app()._register(handle, wire.OCC_COLOR_CHANGED, (...args: unknown[]) => onColor(...args.slice(0, -1), Color.fromHex(args[args.length - 1] as number)));
  }
  setGrow(handle, opts);
  return handle;
}

export type TimePickerOptions = GrowOption & { value?: CivilTime | Signal<CivilTime> | FieldRef; step?: number; onChange?: Handler };

/** A time picker over civil times — hours and minutes, no seconds.
 * `step` is the minute granularity (1, 5, 10, 15 or 30) and a pick snaps
 * to it. */
export function timePicker(opts: TimePickerOptions = {}): Widget {
  const handle = widget(wire.KIND_TIME_PICKER);
  if (opts.step !== undefined) records().push(wire.tx_set_minute_step(handle.id, Number(opts.step)));
  if (opts.value !== undefined) {
    if (opts.value instanceof Signal) records().push(wire.tx_bind_time(handle.id, opts.value.id));
    else if (opts.value instanceof FieldRef) {
      pickerField("a time picker", opts.value, CivilTime, "kaya.CivilTime");
      records().push(wire.tx_bind_time_element(handle.id, opts.value._level(), opts.value._index));
    } else records().push(wire.tx_set_time(handle.id, ...timeParts("a time picker's value", opts.value)));
  }
  const onChange = opts.onChange;
  if (onChange !== undefined) {
    app()._register(handle, wire.OCC_TIME_CHANGED, (...args: unknown[]) => onChange(...args.slice(0, -1), civilTime(args[args.length - 1] as number)));
  }
  setGrow(handle, opts);
  return handle;
}

export type TextInputOptions = GrowOption & { text?: string; onChange?: Handler; onSubmit?: Handler; placeholder?: string };

/** What a credential field holds (docs/autofill-plan.md A2): the passwords
 * on a secure field only, username, email and phone on an entry only, a
 * one-time code on either (A3), refused at the root otherwise. */
export type ContentType = "none" | "username" | "password" | "new_password" | "one_time_code" | "email" | "phone";

const CONTENT_TYPES: Record<ContentType, number> = {
  none: wire.CONTENT_TYPE_NONE,
  username: wire.CONTENT_TYPE_USERNAME,
  password: wire.CONTENT_TYPE_PASSWORD,
  new_password: wire.CONTENT_TYPE_NEW_PASSWORD,
  one_time_code: wire.CONTENT_TYPE_ONE_TIME_CODE,
  email: wire.CONTENT_TYPE_EMAIL,
  phone: wire.CONTENT_TYPE_PHONE,
};

function contentTypeValue(name: ContentType): number {
  const content = Object.hasOwn(CONTENT_TYPES, name) ? CONTENT_TYPES[name] : undefined;
  if (content === undefined) throw new Error(`kaya: contentType must be one of ${JSON.stringify(Object.keys(CONTENT_TYPES))}, got ${JSON.stringify(name)}`);
  return content;
}

export type CredentialInputOptions = TextInputOptions & { contentType?: ContentType };

/** A single-line text field. Uncontrolled, by doctrine: the widget owns
 * its text and reports each edit to onChange; there is no read-back.
 *
 * `onSubmit(text)` — fn(row, text) for a stamped copy — is the text the
 * user SUBMITTED, Return here (docs/submit-plan.md S1). */
export function entry(opts: CredentialInputOptions = {}): Widget {
  const handle = widget(wire.KIND_ENTRY);
  if (opts.text !== undefined) records().push(wire.tx_set_text(handle.id, textValue("entry text", opts.text)));
  if (opts.placeholder !== undefined) handle.placeholder(opts.placeholder);
  if (opts.contentType !== undefined) handle.contentType(opts.contentType);
  if (opts.onChange !== undefined) app()._register(handle, wire.OCC_TEXT_CHANGED, opts.onChange);
  if (opts.onSubmit !== undefined) app()._register(handle, wire.OCC_SUBMITTED, opts.onSubmit);
  setGrow(handle, opts);
  return handle;
}

export type TextAreaOptions = TextInputOptions & { rich?: boolean; submits?: boolean; ownUndo?: boolean; onEdit?: Handler; onFormat?: Handler; onSelection?: Handler; document?: FieldRef };

/** A stamped copy's document, bound to a `Document` FIELD of its row
 * (docs/rich-text-plan.md §19): `rich` FIRST — the core refuses
 * `document` without it — then the binding, and the node is recorded so
 * a copy's own edit or format act folds into the row. */
function bindDocument(handle: Widget, field: unknown): void {
  if (!(field instanceof FieldRef)) {
    throw new TypeError(
      `kaya: textarea {document} takes a Document field of the enclosing For's row (row.body), not ${runtime.describe(field)} — a LIVE textarea's document is setDocument(doc), which names the widget`,
    );
  }
  const owner = _forCollections[_forCollections.length - 1];
  if (owner === undefined) {
    throw new Error("kaya: textarea {document} is the TEMPLATE zone's rich spelling — it binds a field of the enclosing For's row, so it belongs inside `for (const row of notes)` (docs/rich-text-plan.md §19)");
  }
  if (field._token !== Document) {
    throw new TypeError("kaya: textarea {document} takes a kaya.Document field; this one is declared with another schema token");
  }
  handle.rich(true);
  records().push(wire.tx_bind_document_element(handle.id, field._level(), field._index));
  app()._documentBinds.set(handle.id, [owner, field._index]);
}

/** A multi-line text editor: the entry's contract over the platform's
 * real multi-line editor.
 *
 * `rich: true` adds the attributed surface (docs/rich-text-plan.md R1):
 * setDocument, applyEdit, format/unformat/setBlock, the document() this
 * binding folds, and the two deltas — onEdit(edit) for every user edit,
 * addressed, beside the whole-text onChange, and onFormat(act) for a
 * toolbar act over a range. onSelection(sel) hears a Selection whenever
 * the selection or what holds over it moves (docs/phone-format-plan.md §3).
 *
 * `document` is the TEMPLATE zone's rich spelling (§19): a Document field
 * of the enclosing For's row, which makes the copy rich and renders that
 * field. The app writes a copy's document by patching its row, and a
 * copy's own acts fold back into the field, so onEdit and onFormat
 * arrive with a row handle that already reads current.
 *
 * `ownUndo: true` puts the history in the app's hands
 * (docs/rich-text-plan.md R6, §14).
 *
 * `submits: true` sends on Return and keeps Shift+Return for the newline
 * (docs/submit-plan.md S2); off, Return is the newline. */
export function textarea(opts: TextAreaOptions = {}): Widget {
  const handle = widget(wire.KIND_TEXTAREA);
  if (opts.text !== undefined) {
    records().push(wire.tx_set_text(handle.id, textValue("textarea text", opts.text)));
    notePlainText(handle.id, opts.text);
  }
  if (opts.document !== undefined) bindDocument(handle, opts.document);
  else if (opts.rich === true) handle.rich(true);
  if (opts.submits === true) handle.submits(true);
  if (opts.ownUndo === true) handle.ownUndo(true);
  if (opts.placeholder !== undefined) handle.placeholder(opts.placeholder);
  if (opts.onChange !== undefined) app()._register(handle, wire.OCC_TEXT_CHANGED, opts.onChange);
  if (opts.onSubmit !== undefined) app()._register(handle, wire.OCC_SUBMITTED, opts.onSubmit);
  if (opts.onEdit !== undefined) app()._register(handle, wire.OCC_TEXT_EDITED, opts.onEdit);
  if (opts.onFormat !== undefined) app()._register(handle, wire.OCC_TEXT_FORMATTED, opts.onFormat);
  if (opts.onSelection !== undefined) app()._register(handle, wire.OCC_TEXT_SELECTED, opts.onSelection);
  setGrow(handle, opts);
  return handle;
}

/** A search field: the entry's uncontrolled contract under the platform's
 * search chrome (docs/search-plan.md), filtering on every keystroke. The
 * clear affordance arrives at onChange with "".
 *
 * Return publishes `onSubmit` with the query (docs/submit-plan.md S2). */
export function search(opts: TextInputOptions = {}): Widget {
  const handle = widget(wire.KIND_SEARCH);
  if (opts.text !== undefined) records().push(wire.tx_set_text(handle.id, textValue("search text", opts.text)));
  if (opts.placeholder !== undefined) handle.placeholder(opts.placeholder);
  if (opts.onChange !== undefined) app()._register(handle, wire.OCC_TEXT_CHANGED, opts.onChange);
  if (opts.onSubmit !== undefined) app()._register(handle, wire.OCC_SUBMITTED, opts.onSubmit);
  setGrow(handle, opts);
  return handle;
}

export type SecureFieldOptions = CredentialInputOptions & {
  revealed?: boolean | Signal<boolean> | FieldRef;
  revealable?: boolean;
  onToggle?: Handler;
};

/** A secure field (docs/secure-entry-plan.md): the entry's contract with
 * the platform masking what is typed. onChange and onSubmit receive the
 * real text; `revealed` shows it, and `revealable: true` gives the field
 * its own show/hide toggle, whose flips reach onToggle(on) — fn(row, on)
 * for a stamped copy (docs/reveal-plan.md V1, V2). */
export function secureField(opts: SecureFieldOptions = {}): Widget {
  const handle = widget(wire.KIND_SECURE_FIELD);
  if (opts.text !== undefined) records().push(wire.tx_set_text(handle.id, textValue("secureField text", opts.text)));
  if (opts.placeholder !== undefined) handle.placeholder(opts.placeholder);
  if (opts.contentType !== undefined) handle.contentType(opts.contentType);
  if (opts.revealed !== undefined) handle.revealed(opts.revealed);
  if (opts.revealable === true) handle.revealable();
  if (opts.onChange !== undefined) app()._register(handle, wire.OCC_TEXT_CHANGED, opts.onChange);
  if (opts.onSubmit !== undefined) app()._register(handle, wire.OCC_SUBMITTED, opts.onSubmit);
  if (opts.onToggle !== undefined) app()._register(handle, wire.OCC_TOGGLED, opts.onToggle);
  setGrow(handle, opts);
  return handle;
}

/** `tint` draws the label in a tint's standalone colour — a constant or,
 * in a template, the row's kaya.Tint field (docs/styling-pass-plan.md Y7). */
// maxLines: at most this many lines, the rest truncated with the platform's
// ellipsis (docs/media-player-plan.md M16 (2)).
export type LabelOptions = GrowOption & { bind?: Bindable; href?: Bindable | string; rich?: boolean; maxLines?: number; tint?: TintValue | TintName | FieldRef };

/** A label: a constant, or `{bind}` for a Signal or the enclosing For's
 * element or field.
 *
 * `rich: true` draws the inline vocabulary READ-ONLY
 * (docs/rich-text-plan.md R8, §15): setDocument and applyEdit are the
 * writes, document() the read, a `block` run is refused, and a plain
 * text write drops the runs. */
export function label(text: string, opts?: LabelOptions): Widget;
export function label(opts: LabelOptions): Widget;
export function label(a: string | LabelOptions, b?: LabelOptions): Widget {
  const [text, opts] = textOrOpts(a, b);
  const handle = widget(wire.KIND_LABEL);
  if (text !== undefined) {
    records().push(wire.tx_set_text(handle.id, textValue("label text", text)));
    notePlainText(handle.id, text);
  }
  if (opts.bind !== undefined) bindText("label", handle, opts.bind);
  if (opts.rich === true) handle.rich(true);
  if (opts.href !== undefined) handle.href(opts.href);
  if (opts.tint !== undefined) {
    if (opts.tint instanceof FieldRef) {
      pickerField("a label's tint", opts.tint, Tint, "kaya.Tint");
      records().push(wire.tx_bind_tint_element(handle.id, opts.tint._level(), opts.tint._index));
    } else records().push(wire.tx_set_tint(handle.id, tintValue(opts.tint)));
  }
  if (opts.maxLines !== undefined) {
    if (!Number.isInteger(opts.maxLines) || opts.maxLines < 1) {
      throw new TypeError(`kaya: maxLines takes a whole number of lines, at least 1, not ${String(opts.maxLines)}`);
    }
    records().push(wire.tx_set_max_lines(handle.id, opts.maxLines));
  }
  setGrow(handle, opts);
  return handle;
}

// `labeled`'s own parameter is named `label`, which shadows the
// constructor it has to call.
const labelOf = label;

/** A label wearing the heading role, in one word (the h1 tradition). */
export function heading(text: string, opts?: LabelOptions): Widget;
export function heading(opts: LabelOptions): Widget;
export function heading(a: string | LabelOptions, b?: LabelOptions): Widget {
  return (typeof a === "string" ? label(a, b) : label(a)).role("heading");
}

/** A label wearing the caption role: the footnote tier. */
export function caption(text: string, opts?: LabelOptions): Widget;
export function caption(opts: LabelOptions): Widget;
export function caption(a: string | LabelOptions, b?: LabelOptions): Widget {
  return (typeof a === "string" ? label(a, b) : label(a)).role("caption");
}

export type ImageSource = Uint8Array | Asset | Signal<unknown> | FieldRef;

/** `bleed: true` extends an image, video view or canvas to the window's
 * edge on each side it touches, in the live zone only
 * (docs/safe-area-plan.md A3, A16). */
export type BleedOption = { bleed?: boolean };

function setBleed(handle: Widget, opts: BleedOption): void {
  if (opts.bleed !== true) return;
  if (handle.isNode) {
    throw new Error("kaya: `bleed` is a LIVE-ZONE declaration — a stamped row never touches the window's edge, so bleed there could only mean nothing (docs/safe-area-plan.md A16)");
  }
  records().push(wire.tx_set_bleed(handle.id, true));
}

export type ImageOptions = GrowOption &
  BleedOption & {
    /** What it is waiting for: a constant, a Signal or the row's
     * ImagePhase field. An image that can be LOADING or FAILED declares
     * its box, `fit` with maxWidth and maxHeight (N2, N3). */
    phase?: ImagePhase | Signal<ImagePhase> | FieldRef;
    fit?: Fit;
    /** Its clip, on the picture and on the loading and failed looks
     * (docs/styling-pass-plan.md Y6). */
    shape?: ShapeValue | ShapeName;
    /** A stamped copy was realized loading with no bytes: its row (N8). */
    onNeeded?: Handler;
    /** That copy went while still loading: its row (N8). */
    onReleased?: Handler;
  };

function phaseRecord(handle: Widget, phase: ImagePhase | Signal<ImagePhase> | FieldRef): Uint8Array {
  if (phase instanceof Signal) return wire.tx_bind_phase(handle.id, phase.id);
  if (phase instanceof FieldRef) {
    pickerField("an image's phase", phase, ImagePhase, "kaya.ImagePhase");
    return wire.tx_bind_phase_element(handle.id, phase._level(), phase._index);
  }
  if (phase instanceof ImagePhase) return wire.tx_set_phase(handle.id, phase._wire);
  throw new TypeError(`kaya: an image's phase takes a kaya.ImagePhase, a Signal of one or a row's ImagePhase field, not ${runtime.describe(phase)}`);
}

export type IconOptions = GrowOption & {
  textScale?: number;
  tint?: TintValue | TintName;
  a11yLabel?: string;
};

/** One symbol of the vocabulary drawn on its own (docs/looks-plan.md §3.1):
 * `textScale` sizes it, `tint` colours it, and it is decorative unless
 * `a11yLabel` names it. In a template the symbol may be the row's
 * kaya.Symbol field. */
export function icon(symbol: SymbolValue | SymbolName | FieldRef, opts: IconOptions = {}): Widget {
  const handle = widget(wire.KIND_ICON);
  setSymbol(handle, symbol);
  if (opts.tint !== undefined) records().push(wire.tx_set_tint(handle.id, tintValue(opts.tint)));
  if (opts.textScale !== undefined) handle.textScale(opts.textScale);
  if (opts.a11yLabel !== undefined) handle.a11yLabel(opts.a11yLabel);
  setGrow(handle, opts);
  return handle;
}

/** An image displaying encoded bytes: the toolkit decodes natively. The
 * source is bytes, an Asset, a Signal, or an element field; `phase`,
 * `fit`, `onNeeded` and `onReleased` are docs/network-images-plan.md's,
 * and `kaya.RowImages` answers the two handlers. */
export function image(source?: ImageSource, opts: ImageOptions = {}): Widget {
  const handle = widget(wire.KIND_IMAGE);
  if ((opts.onNeeded !== undefined || opts.onReleased !== undefined) && !handle.isNode) {
    throw new Error(
      "kaya: onNeeded and onReleased belong to a stamped image — the core says when a ROW's copy needs its bytes, and a live image is written through its own signal (docs/network-images-plan.md N8)",
    );
  }
  if (source !== undefined) records().push(sourceRecord("image source", handle, source));
  if (opts.fit !== undefined) records().push(wire.tx_set_fit(handle.id, fitValue(opts.fit)));
  if (opts.shape !== undefined) records().push(wire.tx_set_shape(handle.id, shapeValue(opts.shape)));
  if (opts.phase !== undefined) records().push(phaseRecord(handle, opts.phase));
  if (opts.onNeeded !== undefined) app()._register(handle, wire.OCC_IMAGE_NEEDED, opts.onNeeded);
  if (opts.onReleased !== undefined) app()._register(handle, wire.OCC_IMAGE_RELEASED, opts.onReleased);
  setGrow(handle, opts);
  setBleed(handle, opts);
  return handle;
}

/** The app's fetch for RowImages: the bytes at a URL, rejecting when it
 * cannot have them; `signal` aborts it once no row waits on it. */
export type ImageFetch = (url: string, signal: AbortSignal) => Promise<Uint8Array>;

export type RowImagesOptions<E> = {
  /** The row's fields: the URL it wants, its bytes and its phase. */
  url: keyof E & string;
  art: keyof E & string;
  phase: keyof E & string;
  /** RowImages.defaultFetch, the platform's `fetch`, unless given. */
  fetch?: ImageFetch;
  limit?: number;
  /** Run inside the write that marks a row FAILED. */
  onError?: (row: RowHandle<E>, reason: string) => void;
};

/** Rows whose image loads on demand (docs/network-images-plan.md N12):
 * give the template image `{ onNeeded: images.needed, onReleased:
 * images.released }`. A row realized LOADING is fetched, at most `limit`
 * at a time; rows sharing a URL share one fetch and one copy of the bytes,
 * kept in an LRU of 32 MB by URL. The result is written after the fetch's
 * await, on the app thread, as ONE conditional write guarded on the row's
 * URL, so a row removed or moved on meanwhile drops it. A released row
 * stops waiting, a URL nobody waits on is not fetched, and a running
 * fetch nobody waits on any more is aborted. */
export class RowImages<E> {
  static readonly LIMIT = 6;
  static readonly BUDGET = 32 << 20;
  private readonly _rows: Collection<E, unknown>;
  private readonly _opts: RowImagesOptions<E>;
  private readonly _fetch: ImageFetch;
  private readonly _queue: string[] = [];
  private readonly _waiting = new Map<string, { rows: Key[][]; abort: AbortController | null }>();
  private readonly _cache = new Map<string, Uint8Array>();
  private _cached = 0;
  private _running = 0;

  constructor(rows: Collection<E, unknown>, opts: RowImagesOptions<E>) {
    const names = [opts.url, opts.art, opts.phase];
    if (!rows._variants.some((v) => v.fields !== null && names.every((n) => v.fields!.has(n)))) {
      throw new Error(`kaya: RowImages names the row's url, art and phase fields, and no record of this collection has all of ${JSON.stringify(names)}`);
    }
    this._rows = rows;
    this._opts = opts;
    this._fetch = opts.fetch ?? RowImages.defaultFetch;
  }

  /** The fetch when the app gives none: the platform's own `fetch`,
   * rejecting for an HTTP error status. */
  static async defaultFetch(url: string, signal: AbortSignal): Promise<Uint8Array> {
    const response = await fetch(url, { signal, headers: { "User-Agent": `kaya/${wire.VERSION}` } });
    if (!response.ok) throw new Error(`HTTP ${response.status} ${response.statusText}`);
    return new Uint8Array(await response.arrayBuffer());
  }

  readonly needed = (row: RowHandle<E>): void => {
    const url = (row as Record<string, unknown>)[this._opts.url];
    if (typeof url !== "string" || url === "") return;
    const keys = [...row.path, row.key];
    const hit = this._cache.get(url);
    if (hit !== undefined) {
      this._cache.delete(url);
      this._cache.set(url, hit);
      this._land([keys], url, hit, null);
      return;
    }
    const waiting = this._waiting.get(url);
    if (waiting !== undefined) {
      waiting.rows.push(keys);
      return;
    }
    this._waiting.set(url, { rows: [keys], abort: null });
    this._queue.push(url);
    this._pump();
  };

  readonly released = (row: RowHandle<E>): void => {
    const keys = [...row.path, row.key];
    for (const [url, waiting] of [...this._waiting]) {
      waiting.rows = waiting.rows.filter((k) => !sameKeys(k, keys));
      if (waiting.rows.length > 0 || waiting.abort === null) continue;
      this._waiting.delete(url);
      waiting.abort.abort();
    }
  };

  private _pump(): void {
    while (this._running < (this._opts.limit ?? RowImages.LIMIT) && this._queue.length > 0) {
      const url = this._queue.shift()!;
      const waiting = this._waiting.get(url)!;
      if (waiting.rows.length === 0) {
        this._waiting.delete(url);
        continue;
      }
      waiting.abort = new AbortController();
      this._running += 1;
      void this._run(url, waiting);
    }
  }

  private async _run(url: string, waiting: { rows: Key[][]; abort: AbortController | null }): Promise<void> {
    const signal = waiting.abort!.signal;
    let data: Uint8Array | null = null;
    let why: string | null = null;
    try {
      data = await this._fetch(url, signal);
    } catch (err) {
      why = err instanceof Error ? err.message : String(err);
    }
    this._running -= 1;
    if (!signal.aborted) {
      if (why !== null) fetchFailed(url, why);
      if (data !== null) this._put(url, data);
      if (this._waiting.get(url) === waiting) this._waiting.delete(url);
      this._land(waiting.rows, url, data, why);
      await app().commit();
    }
    this._pump();
  }

  private _put(url: string, data: Uint8Array): void {
    const old = this._cache.get(url);
    if (old !== undefined) this._cached -= old.length;
    this._cache.delete(url);
    this._cache.set(url, data);
    this._cached += data.length;
    for (const [oldest, bytes] of this._cache) {
      if (this._cached <= RowImages.BUDGET || this._cache.size <= 1) break;
      this._cache.delete(oldest);
      this._cached -= bytes.length;
    }
  }

  private _land(rows: Key[][], url: string, data: Uint8Array | null, why: string | null): void {
    const { url: urlField, art, phase, onError } = this._opts;
    for (const keys of rows) {
      const path = keys.slice(0, -1);
      const bound = path.length === 0 ? this._rows : this._rows.at(...path);
      const changes = (data !== null ? { [art]: data, [phase]: ImagePhase.SHOWN } : { [phase]: ImagePhase.FAILED }) as Partial<E>;
      bound.patch(keys[keys.length - 1]!, changes, { when: { [urlField]: url } as Partial<E> });
      if (why !== null && onError !== undefined) onError(rowHandle(this._rows as Collection<unknown, unknown>, keys) as RowHandle<E>, why);
    }
  }
}

// docs/traps.md, "The sockets a stale freeze destroyed": one write, the
// same line in all nine bindings.
function fetchFailed(url: string, why: string): void {
  process.stderr.write(`kaya: row image fetch failed: ${url}: ${why.replace(/[\n\r]/g, " ")}\n`);
}

function sameKeys(a: readonly Key[], b: readonly Key[]): boolean {
  return a.length === b.length && a.every((k, i) => k === b[i]);
}

// --------------------------------------------------------------- canvas

// The five canvas vocabularies, by the names every binding spells them
// with. The NUMBERS come from the generated wire file, never retyped.
const PAINTS: Record<string, number> = {
  series: wire.PAINT_SERIES,
  series_fill: wire.PAINT_SERIES_FILL,
  grid: wire.PAINT_GRID,
  axis: wire.PAINT_AXIS,
  ground: wire.PAINT_GROUND,
  up: wire.PAINT_UP,
  down: wire.PAINT_DOWN,
  up_fill: wire.PAINT_UP_FILL,
  down_fill: wire.PAINT_DOWN_FILL,
};
const FILL_RULES: Record<string, number> = { nonzero: wire.FILL_RULE_NONZERO, even_odd: wire.FILL_RULE_EVEN_ODD };
const TEXT_ALIGNS: Record<string, number> = { start: wire.TEXT_ALIGN_START, middle: wire.TEXT_ALIGN_MIDDLE, end: wire.TEXT_ALIGN_END };
const TEXT_BASELINES: Record<string, number> = {
  alphabetic: wire.TEXT_BASELINE_ALPHABETIC,
  middle: wire.TEXT_BASELINE_MIDDLE,
  top: wire.TEXT_BASELINE_TOP,
  bottom: wire.TEXT_BASELINE_BOTTOM,
};
export type Paint = "series" | "series_fill" | "grid" | "axis" | "ground" | "up" | "down" | "up_fill" | "down_fill";
export type FillRule = "nonzero" | "even_odd";
export type TextAlign = "start" | "middle" | "end";
export type TextBaseline = "alphabetic" | "middle" | "top" | "bottom";

function drawVocab(table: Record<string, number>, what: string, name: string): I64 {
  const v = table[name];
  if (v === undefined) throw new Error(`kaya: ${JSON.stringify(name)} is not a canvas ${what}; the vocabulary is ${Object.keys(table).sort().join(", ")}`);
  return new I64(v);
}

/** The drawing scope's recorder: immediate-mode calls, recorded, ONE
 * record submitted when the scope closes (docs/canvas-plan.md §2.1). */
export class Draw {
  readonly viewbox: [number, number];
  /** @internal */ readonly _ops: wire.WireValue[] = [];

  /** @internal */
  constructor(viewbox: [number, number]) {
    this.viewbox = viewbox;
  }

  private _op(code: number, ...operands: wire.WireValue[]): this {
    this._ops.push(new I64(code), ...operands);
    return this;
  }

  moveTo(x: number, y: number): this {
    return this._op(wire.DRAW_OP_MOVE_TO, Number(x), Number(y));
  }

  lineTo(x: number, y: number): this {
    return this._op(wire.DRAW_OP_LINE_TO, Number(x), Number(y));
  }

  close(): this {
    return this._op(wire.DRAW_OP_CLOSE);
  }

  /** moveTo the first point and lineTo the rest. */
  polyline(points: readonly (readonly [number, number])[]): this {
    points.forEach(([x, y], i) => (i === 0 ? this.moveTo(x, y) : this.lineTo(x, y)));
    return this;
  }

  /** Stroke the built path and clear it. `width` is in points and does
   * NOT carry the viewbox stretch (docs/canvas-plan.md §3.2). */
  stroke(paint: Paint, width = 1): this {
    return this._op(wire.DRAW_OP_STROKE, drawVocab(PAINTS, "paint role", paint), Number(width));
  }

  /** Fill the built path and clear it. */
  fill(paint: Paint, rule: FillRule = "nonzero"): this {
    return this._op(wire.DRAW_OP_FILL, drawVocab(PAINTS, "paint role", paint), drawVocab(FILL_RULES, "fill rule", rule));
  }

  /** Select the face for subsequent text ops; `""` is kaya's own
   * embedded default face. */
  font(size: number, asset = "", weight = 400): this {
    return this._op(wire.DRAW_OP_FONT, String(asset), Number(size), new I64(Math.trunc(weight)));
  }

  /** Draw ONE LINE with its anchor at (x, y). A line break is refused by
   * the core (docs/canvas-plan.md §3.3). */
  text(x: number, y: number, s: string, opts: { paint?: Paint; align?: TextAlign; baseline?: TextBaseline } = {}): this {
    return this._op(
      wire.DRAW_OP_TEXT,
      Number(x),
      Number(y),
      drawVocab(PAINTS, "paint role", opts.paint ?? "axis"),
      drawVocab(TEXT_ALIGNS, "text align", opts.align ?? "start"),
      drawVocab(TEXT_BASELINES, "text baseline", opts.baseline ?? "alphabetic"),
      String(s),
    );
  }

  /** Draw a core-held image (a reader's frame, a loaded image) into the
   * rectangle at (x, y), `w` by `h` (docs/media-plan.md §8 ruling 3). kaya
   * rasterizes it with the rest of the drawing; an image that holds no
   * picture, or was released, is refused. */
  image(image: Image, x: number, y: number, w: number, h: number): this {
    if (!(image instanceof Image)) throw new TypeError(`kaya: Draw.image takes a kaya.Image, not ${runtime.describe(image)}`);
    return this._op(wire.DRAW_OP_IMAGE, new I64(image.id), Number(x), Number(y), Number(w), Number(h));
  }
}

export type Size = [width: number, height: number];
export type CanvasOptions = GrowOption & BleedOption & { fixed?: boolean; onDraw?: (d: Draw, size: Size) => void; onTick?: (d: Draw, size: Size, time: number) => void };

/** WHAT THIS CANVAS DOES WITH A TRACK THAT IS NOT ITS VIEWBOX
 * (docs/canvas-plan.md §3.2.1). `scale` is spelled by declaring nothing.
 * THE HANDLER IS THE DECLARATION: registering it and putting the policy
 * on the wire are ONE act. */
function sizePolicy(handle: Widget, opts: CanvasOptions): void {
  const declared = (["fixed", "onDraw", "onTick"] as const).filter((k) => opts[k]);
  if (declared.length === 0) return;
  if (declared.length > 1) throw new Error(`kaya: a canvas declares ONE size policy, not ${declared.join(" and ")} (docs/canvas-plan.md §3.2.1)`);
  if (handle.isNode) {
    throw new Error("kaya: the size policy is a LIVE-ZONE declaration in this slice — a canvas inside a row template keeps `scale` (docs/deferred.md, the template-zone size policy entry)");
  }
  let policy: number;
  if (opts.fixed) policy = wire.SIZE_POLICY_FIXED;
  else if (opts.onDraw !== undefined) {
    policy = wire.SIZE_POLICY_REDRAW;
    app()._registerDraw(handle, policy, opts.onDraw);
  } else {
    policy = wire.SIZE_POLICY_TICK;
    app()._registerDraw(handle, policy, opts.onTick!);
  }
  records().push(wire.tx_set_size_policy(handle.id, policy));
}

/** A drawing surface. `viewbox` is the [width, height] coordinate system
 * the ops are written in AND the canvas's natural size in points
 * (docs/canvas-plan.md §3.2). Declare what it draws with
 * `handle.draw((d) => ...)`. `fixed`, `onDraw(d, size)` and `onTick(d,
 * size, time)` are the three size policies; declaring none is `scale`. */
export function canvas(viewbox: Size, opts: CanvasOptions = {}): Widget {
  const [w, h] = viewbox;
  const handle = widget(wire.KIND_CANVAS);
  _canvasViewboxes.set(handle.id, [Number(w), Number(h)]);
  // A canvas is declared at its viewbox, empty, so its natural size is the viewbox before any drawing (docs/traps.md, a redraw canvas's natural size).
  handle.draw(() => {});
  setGrow(handle, opts);
  sizePolicy(handle, opts);
  setBleed(handle, opts);
  return handle;
}

/** A For over `coll`: the body declares the template and receives the
 * element — a Row of FieldRefs, the scalar Element, or a sum's Cases. */
export function forEach<E, R>(coll: Collection<E, R>, body: (element: R) => void): Widget {
  if (!(coll instanceof Collection)) throw new TypeError("kaya: forEach binds the collection itself, not an instance — drop the .at(...)");
  const template = new Template(wire.tx_create_for, coll._id, true, coll as Collection<unknown, unknown>);
  const element = template.enter() as R;
  body(element);
  template.exit();
  return template.handle;
}

/** A When over a boolean signal: stamps its template on true, unstamps
 * on false. */
export function when(sig: Signal<boolean>, body: () => void): Widget {
  const template = new Template(wire.tx_create_when, sig.id, false);
  template.enter();
  body();
  template.exit();
  return template.handle;
}

// ---------------------------------------------------------------- app

export type WindowProps = {
  title?: string;
  width?: number;
  height?: number;
  vetoClose?: boolean;
  dirty?: boolean;
  /** The OPT-OUT from window memory (docs/tasks-s4-plan.md P4): a
   * desktop window reopens at the frame the previous process left
   * unless this is false. Inert on the phones. */
  rememberFrame?: boolean;
  panes?: number;
  sectionsPresentation?: SectionsPresentationName;
  /** The app's OWN light/dark choice, applied process-wide from the
   * default window (kaya.APPEARANCE_SYSTEM / _LIGHT / _DARK,
   * docs/tasks-s2b-plan.md R1-R3). */
  appearance?: AppearanceName;
  inset?: number;
  /** Whether the window fills its screen (docs/fullscreen-plan.md). */
  fullscreen?: boolean;
  /** Draws the platform's "+" beside this window's documents
   * (docs/doctabs-plan.md §2). */
  newDocument?: boolean;
};

export type WindowOptions = WindowProps & {
  onCloseRequested?: () => void;
  onClosed?: () => void;
  onUndone?: (label: string, delta: UndoDelta) => void;
  onRedone?: (label: string, delta: UndoDelta) => void;
  /** Fires when the USER changes fullscreen through the platform's own
   * door; the app's own write never echoes (docs/fullscreen-plan.md). */
  onFullscreenChanged?: (on: boolean) => void;
  /** Fires per press of the "+" (docs/doctabs-plan.md §2.3). */
  onNewDocument?: () => void;
  /** Fires when the user closes the native window while a document it
   * shows arms interceptClose; nothing has closed. */
  onDocumentsCloseRequested?: (documents: number[]) => void;
  /** Fires when the user moves documents out into a new native window,
   * which kaya names; the app builds its chrome and regions as it did
   * this one's. */
  onDocumentsDetached?: (window: number, documents: number[]) => void;
  windowId?: number;
  /** createWindow only: take back the session scope the window was saved
   * under (docs/restoration-plan.md SR9). */
  restore?: number;
};

export type DocumentOptions = {
  title?: string | Signal<string>;
  tooltip?: string | Signal<string>;
  dirty?: boolean | Signal<boolean>;
  interceptClose?: boolean | Signal<boolean>;
  /** Fires each time the USER makes this document active, never for
   * selectDocument. */
  onSelected?: () => void;
  /** Fires per user close while interceptClose is armed; nothing has
   * closed — answer with closeDocument to agree. */
  onCloseRequested?: () => void;
  /** Fires when the user closed it unarmed, never for closeDocument. */
  onClosed?: () => void;
  /** Fires when the user drags it to another place or window. */
  onMoved?: (window: number, index: number) => void;
  window?: number;
  /** Take back the session scope the document was saved under (SR9). */
  restore?: number;
};

/** The window construct's props, emitted into the ambient transaction —
 * ONE place, so the scene scope and the live call cannot drift apart. */
function windowProps(window: number, p: WindowProps): void {
  const recs = records();
  if (p.title !== undefined) recs.push(wire.tx_set_window_title(window, String(p.title)));
  if (p.vetoClose !== undefined) recs.push(wire.tx_set_window_veto_close(window, Boolean(p.vetoClose)));
  if (p.dirty !== undefined) recs.push(wire.tx_set_window_dirty(window, Boolean(p.dirty)));
  if (p.rememberFrame !== undefined) recs.push(wire.tx_set_window_remember_frame(window, Boolean(p.rememberFrame)));
  if (p.panes !== undefined) recs.push(wire.tx_set_window_panes(window, Math.trunc(p.panes)));
  if (p.sectionsPresentation !== undefined) recs.push(wire.tx_set_window_sections_presentation(window, sectionsPresentationValue(p.sectionsPresentation)));
  if (p.appearance !== undefined) recs.push(wire.tx_set_window_appearance(window, appearanceValue(p.appearance)));
  if (p.inset !== undefined) recs.push(wire.tx_set_window_inset(window, Number(p.inset)));
  if (p.fullscreen !== undefined) recs.push(wire.tx_set_window_fullscreen(window, Boolean(p.fullscreen)));
  if (p.newDocument !== undefined) recs.push(wire.tx_set_window_new_document(window, Boolean(p.newDocument)));
  if (p.width !== undefined || p.height !== undefined) {
    if (p.width === undefined || p.height === undefined) throw new Error("kaya: window width and height travel together");
    recs.push(wire.tx_set_window_width(window, Number(p.width)));
    recs.push(wire.tx_set_window_height(window, Number(p.height)));
  }
}

type ScopeKind = "window" | "build" | "push" | "section" | "sheet" | "dock" | "document";

/** One scene scope: a transaction with a mount on exit (window, entry,
 * section) or without one (build). Entries and sections NEST inside an
 * open transaction; windows and builds do not. Threads the body's return
 * value back out (docs/js-plan.md §1). */
function runScope<T>(kind: ScopeKind, body: () => T, surface: number, open: () => void): T;
function runScope(kind: ScopeKind, body: undefined, surface: number, open: () => void): undefined;
function runScope<T>(
  kind: ScopeKind,
  body: (() => T) | undefined,
  surface: number,
  open: () => void,
): T | undefined {
  requireAppThread();
  if (kind === "push" || kind === "section" || kind === "sheet" || kind === "dock" || kind === "document") {
    const nested = _tx !== null;
    if (!nested) {
      _tx = [];
      _journal = new Map();
    }
    const outer: [boolean, Handle | null] = [_recording, _pendingRoot];
    _recording = true;
    _pendingRoot = null;
    let failed = false;
    let result: T | undefined;
    try {
      open();
      if (body !== undefined) result = body();
    } catch (e) {
      failed = true;
      throw e;
    } finally {
      const root = pendingRoot();
      [_recording, _pendingRoot] = outer;
      if (failed) {
        if (!nested) {
          _tx = null;
          _journal = null;
        }
      } else {
        if (root === null) {
          if (!nested) {
            _tx = null;
            _journal = null;
          }
          throw new Error("kaya: pushEntry()/addSection()/sheet()/dock()/addDocument()/addRegion() body declared no root container");
        }
        _tx!.push(wire.tx_mount(surface, root.id));
        if (!nested) {
          const recs = _tx!;
          _tx = null;
          _journal = null;
          ship(recs);
        }
      }
    }
    return result;
  }
  if (_tx !== null && _implicit) commitImplicit();
  if (_tx !== null) throw new Error("kaya: transactions do not nest");
  _tx = [];
  _journal = new Map();
  _pendingRoot = null;
  _recording = kind === "window";
  let threw = false;
  let result: T | undefined;
  try {
    open();
    if (body !== undefined) result = body();
  } catch (e) {
    threw = true;
    throw e;
  } finally {
    _recording = false;
    const recs = _tx!;
    _tx = null;
    const journal = _journal!;
    _journal = null;
    const abandoned = _openTraces.splice(0);
    _menuScopes.splice(0);
    if (threw || abandoned.length > 0) {
      _tplDepth = 0;
      _parents.splice(0);
      _forStack.splice(0);
      _forCollections.splice(0);
    }
    if (threw) {
      for (const restore of journal.values()) restore();
    } else if (abandoned.length > 0) {
      for (const restore of journal.values()) restore();
      throw new Error(
        "kaya: a `for (const t of coll)` template never closed — the loop body must run to completion (no break/return); conditional rendering is kaya.when",
      );
    } else {
      const root = pendingRoot();
      if (kind === "window" && root !== null) recs.push(wire.tx_mount(surface, root.id));
      ship(recs);
    }
  }
  return result;
}

export type EntryOptions = { title?: string; interceptBack?: boolean; onPopped?: () => void; onBack?: () => void; window?: number };
export type SheetOptions = {
  title?: string;
  interceptDismiss?: boolean;
  detent?: DetentName;
  onDismissed?: () => void;
  onDismissRequested?: () => void;
  parent?: number;
};
export type SectionOptions = { title?: string; symbol?: SymbolValue | SymbolName; badge?: number | Signal<number>; onSelected?: () => void; window?: number };
export type BarMenuOptions = MenuOptions & { window?: number };
export type BarRadioGroupOptions = RadioGroupOptions & { window?: number };

// --- MEDIA (docs/media-plan.md): the player, the video view, the session --

/** What a player reads (docs/media-plan.md §2), the wire's own words. */
export type PlayerState = "idle" | "loading" | "ready" | "playing" | "paused" | "ended" | "failed";
/** Why a player cannot play: the closed reason (docs/media-plan.md §7a). */
export type MediaFailure = "unsupported_codec" | "unsupported_container" | "not_found" | "network" | "decode_error" | "resources" | "timeout" | "no_track";
/** What the system's media controls ask of the app's session (§5). */
export type SessionAction = "play" | "pause" | "stop" | "seek_to" | "seek_forward" | "seek_backward" | "next" | "previous";
/** What the session states while no player is attached. */
export type PlaybackState = "none" | "playing" | "paused";
/** How a video view fits its picture (§3). */
export type Fit = "contain" | "cover" | "fill";

const PLAYER_STATES: ReadonlyMap<number, PlayerState> = new Map([
  [wire.PLAYER_STATE_IDLE, "idle"],
  [wire.PLAYER_STATE_LOADING, "loading"],
  [wire.PLAYER_STATE_READY, "ready"],
  [wire.PLAYER_STATE_PLAYING, "playing"],
  [wire.PLAYER_STATE_PAUSED, "paused"],
  [wire.PLAYER_STATE_ENDED, "ended"],
  [wire.PLAYER_STATE_FAILED, "failed"],
] as const);

const MEDIA_FAILURES: ReadonlyMap<number, MediaFailure> = new Map([
  [wire.MEDIA_FAILURE_UNSUPPORTED_CODEC, "unsupported_codec"],
  [wire.MEDIA_FAILURE_UNSUPPORTED_CONTAINER, "unsupported_container"],
  [wire.MEDIA_FAILURE_NOT_FOUND, "not_found"],
  [wire.MEDIA_FAILURE_NETWORK, "network"],
  [wire.MEDIA_FAILURE_DECODE_ERROR, "decode_error"],
  [wire.MEDIA_FAILURE_RESOURCES, "resources"],
  [wire.MEDIA_FAILURE_TIMEOUT, "timeout"],
  [wire.MEDIA_FAILURE_NO_TRACK, "no_track"],
] as const);

const SESSION_ACTIONS: Record<SessionAction, number> = {
  play: wire.SESSION_ACTION_PLAY,
  pause: wire.SESSION_ACTION_PAUSE,
  stop: wire.SESSION_ACTION_STOP,
  seek_to: wire.SESSION_ACTION_SEEK_TO,
  seek_forward: wire.SESSION_ACTION_SEEK_FORWARD,
  seek_backward: wire.SESSION_ACTION_SEEK_BACKWARD,
  next: wire.SESSION_ACTION_NEXT,
  previous: wire.SESSION_ACTION_PREVIOUS,
};

const PLAYBACK_STATES: Record<PlaybackState, number> = {
  none: wire.PLAYBACK_STATE_NONE,
  playing: wire.PLAYBACK_STATE_PLAYING,
  paused: wire.PLAYBACK_STATE_PAUSED,
};

const FITS: Record<Fit, number> = { contain: wire.FIT_CONTAIN, cover: wire.FIT_COVER, fill: wire.FIT_FILL };

function fitValue(name: Fit): number {
  const fit = FITS[name];
  if (fit === undefined) throw new Error(`kaya: fit must be one of ${JSON.stringify(Object.keys(FITS))}, got ${JSON.stringify(name)}`);
  return fit;
}

// kaya::Aspect::pack, each part saturated at i32's bounds as the other eight
// bindings do; the core refuses a part outside 1..=65535 naming the prop and
// the number given.
function packAspect(width: number, height: number): bigint {
  for (const part of [width, height]) {
    if (!Number.isInteger(part)) throw new TypeError(`kaya: an aspect part is a whole number, not ${String(part)}`);
  }
  const sat = (v: number): number => Math.min(Math.max(v, -(2 ** 31)), 2 ** 31 - 1);
  return (BigInt(sat(width)) << 32n) | BigInt(sat(height) >>> 0);
}

// wire.tx_set_aspect's record. A width of 2^21 or more packs past a safe
// integer, which the wire's I64 refuses before the core could, so that record
// is written here in tx_set_aspect's layout (kaya_app_checks.ts holds the two
// byte for byte) and the core's refusal prints the width the app gave.
function aspectRecord(id: number, width: number, height: number): Uint8Array {
  const packed = packAspect(width, height);
  if (Number.isSafeInteger(Number(packed))) return wire.tx_set_aspect(id, Number(packed));
  const body = new Uint8Array(32);
  const view = new DataView(body.buffer);
  view.setBigUint64(0, BigInt(id), true);
  view.setUint32(8, wire.PROP_ASPECT, true);
  view.setUint32(12, wire.SOURCE_CONST, true);
  view.setUint32(16, wire.VALUE_I64, true);
  view.setUint32(20, 8, true);
  view.setBigInt64(24, packed, true);
  return wire.record(wire.TX_SET_PROPERTY, body);
}

function known<T>(table: ReadonlyMap<number, T>, code: number, what: string): T {
  const word = table.get(code);
  if (word === undefined) throw new Error(`kaya: a ${what} carries ${code}, which this build does not know`);
  return word;
}

/** Where a player reads its media from: an asset under the app's asset
 * root, an http(s) URL, or a file the user picked. Never bytes
 * (docs/media-plan.md §2). */
export class MediaSource {
  /** @internal */ readonly _path: string | I64;

  private constructor(path: string | I64) {
    this._path = path;
  }

  static asset(name: string): MediaSource {
    return new MediaSource(textValue("MediaSource.asset", name));
  }

  static url(url: string): MediaSource {
    return new MediaSource(textValue("MediaSource.url", url));
  }

  /** The picked file itself, which the platform's player opens however
   * the platform names it: a path, a content:// URI, an iOS URL. */
  static picked(file: PickedFile): MediaSource {
    if (!(file instanceof PickedFile)) throw new TypeError(`kaya: MediaSource.picked takes a kaya.PickedFile, not ${runtime.describe(file)}`);
    return new MediaSource(new I64(file.handle));
  }

  toString(): string {
    return typeof this._path === "string" ? this._path : `picked ${this._path.value}`;
  }
}

function mediaPath(what: string, source: unknown): string | I64 {
  if (!(source instanceof MediaSource)) throw new TypeError(`kaya: ${what} takes a kaya.MediaSource (asset, url or picked), not ${runtime.describe(source)}`);
  return source._path;
}

/** A player's tracks (docs/media-plan.md §3): BCP 47 tags in the
 * platform's order, a sidecar caption track last, and the selections,
 * 0-based, null for none. */
export type Tracks = {
  readonly audio: readonly string[];
  readonly captions: readonly string[];
  readonly audioSelected: number | null;
  readonly captionSelected: number | null;
};

export type PlayerOptions = {
  source?: MediaSource;
  speed?: number;
  /** 0..1, relative to the system volume. */
  volume?: number;
  muted?: boolean;
  loop?: boolean;
  /** A sidecar WebVTT file, listed as the last caption track (§3). */
  captions?: MediaSource;
  captionsLanguage?: string;
  onState?: (state: PlayerState) => void;
  onEnded?: () => void;
  /** The closed reason, and the platform's sentence, which no two word alike. */
  onFailed?: (reason: MediaFailure, detail: string) => void;
  onSeekCompleted?: (positionMs: number) => void;
  /** The playhead, every KAYA_MEDIA_POSITION_TICK_MS while playing. */
  onPosition?: (positionMs: number) => void;
  onTracks?: (tracks: Tracks) => void;
  onCue?: (text: string) => void;
};

/** A media player (docs/media-plan.md §2): an object the app holds, with
 * no place in the layout, shown by `kaya.video`; shown by none it is
 * audio. Its readings are the last occurrence the loop took; its commands
 * ride the ambient transaction. */
export class Player {
  readonly id: number;
  private _state: PlayerState = "idle";
  private _failure: MediaFailure | null = null;
  private _detail = "";
  private _positionMs = 0;
  private _durationMs = 0;
  private _width = 0;
  private _height = 0;
  private _tracks: Tracks = { audio: [], captions: [], audioSelected: null, captionSelected: null };
  private _cue = "";
  private _heardSource = 0;
  /** @internal */ _opts: PlayerOptions = {};

  /** @internal */
  constructor(id: number) {
    this.id = id;
  }

  get state(): PlayerState {
    return this._state;
  }

  get failure(): MediaFailure | null {
    return this._failure;
  }

  get detail(): string {
    return this._detail;
  }

  get positionMs(): number {
    return this._positionMs;
  }

  get durationMs(): number {
    return this._durationMs;
  }

  /** The picture's width; 0 for audio. */
  get width(): number {
    return this._width;
  }

  get height(): number {
    return this._height;
  }

  get tracks(): Tracks {
    return this._tracks;
  }

  /** The caption cue current on the player's clock, "" for none. */
  get cue(): string {
    return this._cue;
  }

  private _prop(prop: number, value: wire.WireValue): void {
    records().push(wire.tx_set_player_prop(this.id, prop, value));
  }

  /** Load `source`, replacing what the player held; it reads `loading`
   * until the platform answers. */
  setSource(source: MediaSource): void {
    this._prop(wire.PPROP_SOURCE, mediaPath("Player.setSource", source));
  }

  /** Back to `idle`. */
  unload(): void {
    this._prop(wire.PPROP_SOURCE, "");
  }

  setSpeed(rate: number): void {
    this._prop(wire.PPROP_SPEED, Number(rate));
  }

  setVolume(volume: number): void {
    this._prop(wire.PPROP_VOLUME, Number(volume));
  }

  setMuted(on: boolean): void {
    this._prop(wire.PPROP_MUTED, Boolean(on));
  }

  setLoop(on: boolean): void {
    this._prop(wire.PPROP_LOOP, Boolean(on));
  }

  /** A sidecar WebVTT file (`language` its BCP 47 tag): kaya parses it
   * and draws its cues, listed as the last caption track. */
  setCaptions(source: MediaSource, language: string): void {
    const path = mediaPath("Player.setCaptions", source);
    this._prop(wire.PPROP_CAPTIONS_LANGUAGE, textValue("a captions language", language));
    this._prop(wire.PPROP_CAPTIONS, path);
  }

  clearCaptions(): void {
    this._prop(wire.PPROP_CAPTIONS, "");
  }

  /** Play; from the start when the player had ended. */
  play(): void {
    records().push(wire.tx_player_command(this.id, wire.PLAYER_COMMAND_PLAY, 0));
  }

  pause(): void {
    records().push(wire.tx_player_command(this.id, wire.PLAYER_COMMAND_PAUSE, 0));
  }

  /** To `ms` from the start; onSeekCompleted hears where it landed. */
  seek(ms: number): void {
    if (typeof ms !== "number" || !Number.isInteger(ms) || ms < 0) throw new RangeError(`kaya: Player.seek takes ms >= 0, not ${runtime.describe(ms)}`);
    records().push(wire.tx_player_command(this.id, wire.PLAYER_COMMAND_SEEK, ms));
  }

  /** Select audio track `index`, 0-based in `tracks.audio`. */
  selectAudio(index: number): void {
    records().push(wire.tx_select_track(this.id, wire.TRACK_KIND_AUDIO, Math.trunc(index) + 1));
  }

  /** Select a caption track, 0-based in `tracks.captions`, or null. */
  selectCaptions(index: number | null): void {
    records().push(wire.tx_select_track(this.id, wire.TRACK_KIND_CAPTION, index === null ? 0 : Math.trunc(index) + 1));
  }

  /** Stop and forget the player; a view showing it goes blank. */
  release(): void {
    records().push(wire.tx_release_player(this.id));
  }

  /** @internal An occurrence of a source the app has replaced
   * (docs/media-plan.md §2 rule 7). */
  _stale(kind: number, payload: unknown): boolean {
    const submitted = runtime.sources.player(this.id);
    if (kind === wire.OCC_PLAYER_CHANGED) {
      const source = Number((payload as unknown[])[5]);
      if (source < submitted) return true;
      this._heardSource = source;
      return false;
    }
    return this._heardSource < submitted;
  }

  /** @internal The mirror follows first, handler or none. */
  _absorb(kind: number, payload: unknown): void {
    if (kind === wire.OCC_PLAYER_CHANGED) {
      const [state, failure, duration, width, height, , detail] = payload as [number, number, number, number, number, number, string];
      this._state = known(PLAYER_STATES, Number(state), "player state");
      this._failure = Number(failure) === wire.MEDIA_FAILURE_NONE ? null : known(MEDIA_FAILURES, Number(failure), "media failure");
      this._detail = String(detail);
      this._durationMs = Number(duration);
      this._width = Number(width);
      this._height = Number(height);
      if (this._state === "loading" || this._state === "idle") this._positionMs = 0;
    } else if (kind === wire.OCC_PLAYER_POSITION || kind === wire.OCC_SEEK_COMPLETED) {
      this._positionMs = Number(payload);
    } else if (kind === wire.OCC_PLAYER_TRACKS) {
      const flat = payload as unknown[];
      const audioSel = Number(flat[0]);
      const captionSel = Number(flat[1]);
      const nAudio = Number(flat[2]);
      const audio = flat.slice(3, 3 + nAudio).map(String);
      const rest = flat.slice(3 + nAudio);
      const captions = rest.slice(1, 1 + Number(rest[0])).map(String);
      this._tracks = { audio, captions, audioSelected: audioSel === 0 ? null : audioSel - 1, captionSelected: captionSel === 0 ? null : captionSel - 1 };
    } else if (kind === wire.OCC_CAPTION_CUE) {
      this._cue = String(payload);
    }
  }

  /** @internal The handlers one occurrence reaches, in order: the state
   * first, then `ended` or `failed`. */
  _handlers(kind: number): [Handler, unknown[]][] {
    const o = this._opts;
    const out: [Handler, unknown[]][] = [];
    if (kind === wire.OCC_PLAYER_CHANGED) {
      if (o.onState !== undefined) out.push([o.onState as Handler, [this._state]]);
      if (this._state === "ended" && o.onEnded !== undefined) out.push([o.onEnded as Handler, []]);
      if (this._state === "failed" && this._failure !== null && o.onFailed !== undefined) out.push([o.onFailed as Handler, [this._failure, this._detail]]);
    } else if (kind === wire.OCC_PLAYER_POSITION && o.onPosition !== undefined) out.push([o.onPosition as Handler, [this._positionMs]]);
    else if (kind === wire.OCC_SEEK_COMPLETED && o.onSeekCompleted !== undefined) out.push([o.onSeekCompleted as Handler, [this._positionMs]]);
    else if (kind === wire.OCC_PLAYER_TRACKS && o.onTracks !== undefined) out.push([o.onTracks as Handler, [this._tracks]]);
    else if (kind === wire.OCC_CAPTION_CUE && o.onCue !== undefined) out.push([o.onCue as Handler, [this._cue]]);
    return out;
  }
}
export type PlayerToken = typeof Player;

/** A media player (docs/media-plan.md §2), created in the ambient
 * transaction: an object with no place in the layout. */
export function player(opts: PlayerOptions = {}): Player {
  const recs = records();
  const p = new Player(app()._next("player"));
  recs.push(wire.tx_create_player(p.id));
  app()._players.set(p.id, p);
  p._opts = opts;
  if (opts.muted !== undefined) p.setMuted(opts.muted);
  if (opts.loop !== undefined) p.setLoop(opts.loop);
  if (opts.speed !== undefined) p.setSpeed(opts.speed);
  if (opts.volume !== undefined) p.setVolume(opts.volume);
  if (opts.captions !== undefined) p.setCaptions(opts.captions, opts.captionsLanguage ?? "und");
  if (opts.source !== undefined) p.setSource(opts.source);
  return p;
}

export type VideoOptions = GrowOption & BleedOption & {
  fit?: Fit;
  /** The box's width:height, whatever the picture's shape; `fit` places
   * the picture in it (§3). */
  aspect?: readonly [width: number, height: number];
  /** How much of the view shows, 0 to 1, as it enters, leaves, moves by a
   * tenth and shows whole — a stamped copy's row first (§7b). */
  onVisibility?: Handler;
  /** Preview a capture instead of showing a player, in the live zone only
   * (docs/capture-plan.md §3); the source is then null. */
  capture?: Capture;
};

/** A video view showing `player` (docs/media-plan.md §3): the platform's
 * own view with its controls off. In a template the source is the row's
 * Player field. A player is shown by one video view at a time (§7b). */
export function video(source: Player | FieldRef | null, opts: VideoOptions = {}): Widget {
  const preview = opts.capture;
  if (preview !== undefined) {
    if (!(preview instanceof Capture)) throw new TypeError(`kaya: a video view previews a kaya.Capture, not ${runtime.describe(preview)}`);
    if (source !== null) throw new Error("kaya: a video view shows a player or previews a capture, never both (docs/capture-plan.md §3)");
    if (_tplDepth > 0) throw new Error("kaya: a video view previews a capture in the live zone only — a row template shows a Player field, never a capture (docs/capture-plan.md §3)");
  }
  const handle = widget(wire.KIND_VIDEO);
  if (preview !== undefined) records().push(wire.tx_set_capture(handle.id, preview.id));
  if (source instanceof Player) records().push(wire.tx_set_player(handle.id, source.id));
  else if (source instanceof FieldRef) {
    pickerField("a video view", source, Player, "kaya.Player");
    records().push(wire.tx_bind_player_element(handle.id, source._level(), source._index));
  } else if (source !== null) throw new TypeError(`kaya: a video view shows a kaya.Player or a row's Player field, not ${runtime.describe(source)}`);
  if (opts.fit !== undefined) {
    records().push(wire.tx_set_fit(handle.id, fitValue(opts.fit)));
  }
  if (opts.aspect !== undefined) records().push(aspectRecord(handle.id, opts.aspect[0], opts.aspect[1]));
  const onVisibility = opts.onVisibility;
  if (onVisibility !== undefined) {
    app()._register(handle, wire.OCC_VIDEO_VISIBILITY, (...args: unknown[]) => onVisibility(...args.slice(0, -1), Number(args[args.length - 1])));
  }
  setGrow(handle, opts);
  setBleed(handle, opts);
  return handle;
}

export type SessionOptions = {
  /** The player the system's controls speak to. */
  player?: Player;
  title?: string;
  artist?: string;
  album?: string;
  /** An asset name, or the picture's bytes or Asset. */
  artwork?: string | Uint8Array | Asset;
  /** The actions the app answers itself through onAction; play, pause and
   * seek_to it leaves out apply to the attached player. */
  handles?: readonly SessionAction[];
  playbackState?: PlaybackState;
  /** `atMs` for seek_to, else 0. */
  onAction?: (action: SessionAction, atMs: number) => void;
};

/** Declare the app's one media session, replacing the last
 * (docs/media-plan.md §5). */
export function session(opts: SessionOptions = {}): void {
  let mask = 0;
  for (const action of opts.handles ?? []) {
    const bit = SESSION_ACTIONS[action];
    if (bit === undefined) throw new Error(`kaya: a session action must be one of ${JSON.stringify(Object.keys(SESSION_ACTIONS))}, got ${JSON.stringify(action)}`);
    mask |= 1 << bit;
  }
  const state = PLAYBACK_STATES[opts.playbackState ?? "none"];
  if (state === undefined) throw new Error(`kaya: a playback state must be one of ${JSON.stringify(Object.keys(PLAYBACK_STATES))}, got ${JSON.stringify(opts.playbackState)}`);
  records().push(
    wire.tx_set_session(
      opts.player?.id ?? 0,
      mask,
      state,
      textValue("a session title", opts.title ?? ""),
      textValue("a session artist", opts.artist ?? ""),
      textValue("a session album", opts.album ?? ""),
      typeof (opts.artwork ?? "") === "string"
        ? textValue("a session artwork", opts.artwork ?? "")
        : new BlobHandle(blobOf(opts.artwork as Asset | Uint8Array)),
    ),
  );
  app()._sessionAction = opts.onAction;
}

/** Whether this platform plays `mime` with `codecs` (an RFC 6381 list):
 * true exactly when loading such media would not fail as
 * unsupported_codec or unsupported_container. No transaction. */
export function canPlay(mime: string, codecs = ""): boolean {
  return runtime.canPlay(textValue("canPlay's mime", mime), textValue("canPlay's codecs", codecs));
}

/** @internal The session action a wire code names. */
function sessionAction(code: number): SessionAction {
  for (const [word, value] of Object.entries(SESSION_ACTIONS)) if (value === code) return word as SessionAction;
  throw new Error(`kaya: a session action carries ${code}, which this build does not know`);
}

// --- THE READER AND THE CORE-HELD IMAGES (docs/media-plan.md §8 rulings
// 3, 4) --------------------------------------------------------------

/** KEYFRAME is the keyframe at or before the time on every platform,
 * EXACT the frame shown at it. */
export type FrameAccuracy = "keyframe" | "exact";

const FRAME_ACCURACIES: Record<FrameAccuracy, number> = { keyframe: wire.FRAME_ACCURACY_KEYFRAME, exact: wire.FRAME_ACCURACY_EXACT };

/** A read's end: completed, cancelled, or failed with the player's closed
 * reason and the platform's sentence. */
export type ReadOutcome =
  | { readonly status: "completed" | "cancelled" }
  | { readonly status: "failed"; readonly failure: MediaFailure; readonly detail: string };

/** What an awaited read rejects with when it gives no answer: cancelled
 * (its reader closed under it) or failed. */
export class ReadError extends Error {
  readonly outcome: ReadOutcome;
  constructor(outcome: ReadOutcome) {
    super(outcome.status === "failed" ? `kaya: the read failed ${outcome.failure}: ${outcome.detail}` : "kaya: the read was cancelled");
    this.name = "ReadError";
    this.outcome = outcome;
  }
}

/** A core-held picture (a reader's frame, a loaded image), the app's
 * until it releases it; `Draw.image` draws it. */
export class Image {
  readonly id: number;

  /** @internal */
  constructor(id: number) {
    this.id = id;
  }

  /** Forget the picture. A drawing declared before keeps showing it until
   * it is declared again. */
  release(): void {
    records().push(wire.tx_release_image(this.id));
  }

  /** The picture's size and premultiplied RGBA8 bytes; null for an image
   * holding none. No transaction. */
  pixels(): { width: number; height: number; bytes: Uint8Array } | null {
    return runtime.imagePixels(this.id);
  }
}

/** One requested time answered: which of the times it is, the time asked,
 * the time of the picture the platform returned, and its image. */
export type Frame = {
  readonly index: number;
  readonly requestedMs: number;
  readonly actualMs: number;
  readonly image: Image;
  readonly width: number;
  readonly height: number;
};

/** A peaks read's answer: a [min, max] pair per channel per
 * `samplesPerPair` frames, computed in the core. */
export class Peaks {
  readonly sampleRate: number;
  readonly samplesPerPair: number;
  readonly channels: number;
  private readonly _data: Int16Array;

  /** @internal */
  constructor(sampleRate: number, samplesPerPair: number, channels: number, data: Int16Array) {
    this.sampleRate = sampleRate;
    this.samplesPerPair = samplesPerPair;
    this.channels = channels;
    this._data = data;
  }

  /** How many pairs per channel. */
  get length(): number {
    return this.channels === 0 ? 0 : Math.floor(this._data.length / (2 * this.channels));
  }

  /** Pair `index`'s [min, max] on `channel`. */
  pair(index: number, channel = 0): [min: number, max: number] {
    if (!(index >= 0 && index < this.length && channel >= 0 && channel < this.channels)) {
      throw new RangeError(`kaya: Peaks.pair(${index}, ${channel}) is outside ${this.length} pairs of ${this.channels} channel(s)`);
    }
    const at = (index * this.channels + channel) * 2;
    return [this._data[at]!, this._data[at + 1]!];
  }
}

type ReadSeat = {
  reader: number;
  onFrame?: ((frame: Frame) => void) | undefined;
  onProgress?: ((doneMs: number, totalMs: number) => void) | undefined;
  onPeaks?: ((peaks: Peaks) => void) | undefined;
  onDone?: ((outcome: ReadOutcome) => void) | undefined;
};

type LoadSeat = { onLoaded?: ((width: number, height: number) => void) | undefined; onFailed?: ((failure: MediaFailure, detail: string) => void) | undefined };

/** @internal The reads the app registered, the read in flight per reader,
 * the reads it gave up, and the image loads it awaits — one object so a
 * rolled-back transaction restores all four together. */
export class ReaderBook {
  reads = new Map<number, ReadSeat>();
  inFlight = new Map<number, number>();
  abandoned = new Set<number>();
  loads = new Map<number, LoadSeat>();

  journal(): void {
    const [reads, inFlight, abandoned, loads] = [new Map(this.reads), new Map(this.inFlight), new Set(this.abandoned), new Map(this.loads)];
    journalOnce(this, () => {
      [this.reads, this.inFlight, this.abandoned, this.loads] = [reads, inFlight, abandoned, loads];
    });
  }

  /** The app gave up on `read`: its answers still to come are not heard,
   * and the images they carry go back with the next commit. */
  abandon(read: number): void {
    this.journal();
    this.abandoned.add(read);
    for (const [reader, inFlight] of this.inFlight) if (inFlight === read) this.inFlight.delete(reader);
  }
}

/** One frames or peaks read in flight on a reader. */
export class Read {
  readonly id: number;
  readonly reader: number;

  /** @internal */
  constructor(id: number, reader: number) {
    this.id = id;
    this.reader = reader;
  }

  /** Stop the read: it ends cancelled, and nothing else of it is heard. */
  cancel(): void {
    const recs = records();
    app()._readerBook.abandon(this.id);
    recs.push(wire.tx_cancel_read(this.reader, this.id));
  }
}

export type FramesOptions = {
  /** Bounds the picture, aspect kept, 0 for no bound on that axis. */
  maxSize?: readonly [width: number, height: number];
  accuracy: FrameAccuracy;
  /** Each time as it is answered, in the platform's order. */
  onFrame?: (frame: Frame) => void;
  /** The read's end; the read's registrations retire with it. */
  onDone?: (outcome: ReadOutcome) => void;
  /** Awaited form only: aborting cancels the read and releases the images
   * it had carried. */
  signal?: AbortSignal;
};

export type PeaksOptions = {
  /** Milliseconds decoded of the total. */
  onProgress?: (doneMs: number, totalMs: number) => void;
  /** The peaks, just before the end. */
  onPeaks?: (peaks: Peaks) => void;
  onDone?: (outcome: ReadOutcome) => void;
  /** Awaited form only: aborting cancels the read. */
  signal?: AbortSignal;
};

function msList(times: readonly number[]): I64[] {
  return times.map((t) => {
    if (!Number.isSafeInteger(t) || t < 0) throw new RangeError(`kaya: Reader.frames takes times in ms >= 0, not ${String(t)}`);
    return new I64(t);
  });
}

function dimension(what: string, v: unknown): number {
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v > 0xffffffff) throw new RangeError(`kaya: ${what} is a whole number of pixels >= 0, not ${String(v)}`);
  return v;
}

/** A media reader (docs/media-plan.md §8 ruling 4): frames and peaks from a
 * source with no player. One read in flight per reader. */
export class Reader {
  readonly id: number;

  /** @internal */
  constructor(id: number) {
    this.id = id;
  }

  private _read(seat: ReadSeat): Read {
    const a = app();
    a._readerBook.journal();
    const read = new Read(a._next("read"), this.id);
    a._readerBook.inFlight.set(this.id, read.id);
    a._readerBook.reads.set(read.id, seat);
    return read;
  }

  /** The awaited half: `seat` collects, the end settles. Aborting gives
   * the read up, releases what it carried and rejects with the reason. */
  private _await<T>(signal: AbortSignal | undefined, issue: (seat: ReadSeat) => Read, collect: ReadSeat, settle: (outcome: ReadOutcome) => T, carried: () => Image[]): Promise<T> {
    if (signal?.aborted) return Promise.reject(signal.reason);
    return new Promise<T>((resolve, reject) => {
      let read: Read | null = null;
      const onAbort = (): void => {
        const a = app();
        if (read === null || !a._readerBook.reads.has(read.id)) return;
        const recs = records();
        a._readerBook.reads.delete(read.id);
        a._readerBook.abandon(read.id);
        for (const image of carried()) recs.push(wire.tx_release_image(image.id));
        recs.push(wire.tx_cancel_read(this.id, read.id));
        reject(signal!.reason);
      };
      collect.onDone = (outcome) => {
        signal?.removeEventListener("abort", onAbort);
        if (outcome.status === "completed") {
          resolve(settle(outcome));
          return;
        }
        const recs = records();
        for (const image of carried()) recs.push(wire.tx_release_image(image.id));
        reject(new ReadError(outcome));
      };
      read = issue(collect);
      signal?.addEventListener("abort", onAbort, { once: true });
    });
  }

  /** One picture per time in `timesMs`, each heard by `onFrame`, then the
   * read's end by `onDone`; with neither, a promise of the frames in
   * index order, rejected with a ReadError when the read is cancelled or
   * fails (the images it had carried released). */
  frames(timesMs: readonly number[], opts: FramesOptions & ({ onFrame: (frame: Frame) => void } | { onDone: (outcome: ReadOutcome) => void })): Read;
  frames(timesMs: readonly number[], opts: FramesOptions): Promise<Frame[]>;
  frames(timesMs: readonly number[], opts: FramesOptions): Read | Promise<Frame[]> {
    const times = msList(timesMs);
    const accuracy = FRAME_ACCURACIES[opts.accuracy];
    if (accuracy === undefined) throw new Error(`kaya: accuracy must be one of ${JSON.stringify(Object.keys(FRAME_ACCURACIES))}, got ${JSON.stringify(opts.accuracy)}`);
    const [mw, mh] = opts.maxSize ?? [0, 0];
    const maxW = dimension("maxSize's width", mw);
    const maxH = dimension("maxSize's height", mh);
    const issue = (seat: ReadSeat): Read => {
      const recs = records();
      const read = this._read(seat);
      const a = app();
      const first = a._reserve("image", times.length);
      recs.push(wire.tx_read_frames(this.id, read.id, first, accuracy, maxW, maxH, times));
      return read;
    };
    if (opts.onFrame !== undefined || opts.onDone !== undefined) return issue({ reader: this.id, onFrame: opts.onFrame, onDone: opts.onDone });
    const frames: Frame[] = [];
    return this._await(
      opts.signal,
      issue,
      { reader: this.id, onFrame: (f) => frames.push(f) },
      () => [...frames].sort((x, y) => x.index - y.index),
      () => frames.map((f) => f.image),
    );
  }

  /** The first audio track's peaks, a [min, max] pair per channel per
   * `samplesPerPair` frames: progress as it decodes, the peaks just before
   * the end; with no handler, a promise of the peaks. */
  peaks(samplesPerPair: number, opts: PeaksOptions & ({ onProgress: (doneMs: number, totalMs: number) => void } | { onPeaks: (peaks: Peaks) => void } | { onDone: (outcome: ReadOutcome) => void })): Read;
  peaks(samplesPerPair: number, opts?: PeaksOptions): Promise<Peaks>;
  peaks(samplesPerPair: number, opts: PeaksOptions = {}): Read | Promise<Peaks> {
    const perPair = dimension("samplesPerPair", samplesPerPair);
    const issue = (seat: ReadSeat): Read => {
      const recs = records();
      const read = this._read(seat);
      recs.push(wire.tx_read_peaks(this.id, read.id, perPair));
      return read;
    };
    if (opts.onProgress !== undefined || opts.onPeaks !== undefined || opts.onDone !== undefined) {
      return issue({ reader: this.id, onProgress: opts.onProgress, onPeaks: opts.onPeaks, onDone: opts.onDone });
    }
    let answer: Peaks = new Peaks(0, perPair, 0, new Int16Array(0));
    return this._await(
      opts.signal,
      issue,
      { reader: this.id, onPeaks: (p) => (answer = p) },
      () => answer,
      () => [],
    );
  }

  /** Forget the reader, cancelling its read in flight. The images it
   * answered with stay the app's. */
  close(): void {
    const recs = records();
    const book = app()._readerBook;
    const read = book.inFlight.get(this.id);
    if (read !== undefined) book.abandon(read);
    recs.push(wire.tx_close_reader(this.id));
  }
}

/** A media reader on `source`, created in the ambient transaction. */
export function reader(source: MediaSource): Reader {
  const path = mediaPath("kaya.reader", source);
  const recs = records();
  const r = new Reader(app()._next("reader"));
  recs.push(wire.tx_open_reader(r.id, path));
  return r;
}

export type LoadImageOptions = {
  onLoaded?: (width: number, height: number) => void;
  onFailed?: (failure: MediaFailure, detail: string) => void;
};

/** A PNG or JPEG decoded by kaya from an asset or a picked file, answered
 * by `onLoaded(width, height)` or `onFailed(reason, detail)`. A drawing may
 * name the image in the same transaction. */
export function loadImage(source: MediaSource, opts: LoadImageOptions = {}): Image {
  const path = mediaPath("kaya.loadImage", source);
  const recs = records();
  const a = app();
  const image = new Image(a._next("image"));
  recs.push(wire.tx_load_image(image.id, path));
  if (opts.onLoaded !== undefined || opts.onFailed !== undefined) {
    a._readerBook.journal();
    a._readerBook.loads.set(image.id, { onLoaded: opts.onLoaded, onFailed: opts.onFailed });
  }
  return image;
}

// --- THE CAPTURE (docs/capture-plan.md): a camera and a microphone in one
// object, its preview, and the frames and samples handed to the app's
// code in the capture's worker ------------------------------------------

/** What a capture reads (docs/capture-plan.md §2), the wire's own words. */
export type CaptureState = "idle" | "starting" | "running" | "interrupted" | "failed";
/** Why a capture cannot run: the closed reason. */
export type CaptureFailure = "denied" | "not_found" | "in_use" | "disconnected" | "unsupported" | "hardware_error" | "timeout";
/** Why a running capture paused, the platform to resume it. */
export type CaptureInterruption = "background" | "another_app" | "system_pressure";
export type CaptureKind = "camera" | "microphone";
export type CameraFacing = "unknown" | "front" | "back" | "external";
/** A capture kind's permission as last heard. */
export type Permission = "prompt" | "granted" | "denied";

const CAPTURE_STATES: ReadonlyMap<number, CaptureState> = new Map([
  [wire.CAPTURE_STATE_IDLE, "idle"],
  [wire.CAPTURE_STATE_STARTING, "starting"],
  [wire.CAPTURE_STATE_RUNNING, "running"],
  [wire.CAPTURE_STATE_INTERRUPTED, "interrupted"],
  [wire.CAPTURE_STATE_FAILED, "failed"],
] as const);

const CAPTURE_FAILURES: ReadonlyMap<number, CaptureFailure> = new Map([
  [wire.CAPTURE_FAILURE_DENIED, "denied"],
  [wire.CAPTURE_FAILURE_NOT_FOUND, "not_found"],
  [wire.CAPTURE_FAILURE_IN_USE, "in_use"],
  [wire.CAPTURE_FAILURE_DISCONNECTED, "disconnected"],
  [wire.CAPTURE_FAILURE_UNSUPPORTED, "unsupported"],
  [wire.CAPTURE_FAILURE_HARDWARE_ERROR, "hardware_error"],
  [wire.CAPTURE_FAILURE_TIMEOUT, "timeout"],
] as const);

const CAPTURE_INTERRUPTIONS: ReadonlyMap<number, CaptureInterruption> = new Map([
  [wire.CAPTURE_INTERRUPTION_BACKGROUND, "background"],
  [wire.CAPTURE_INTERRUPTION_ANOTHER_APP, "another_app"],
  [wire.CAPTURE_INTERRUPTION_SYSTEM_PRESSURE, "system_pressure"],
] as const);

const CAPTURE_KINDS: ReadonlyMap<number, CaptureKind> = new Map([
  [wire.CAPTURE_KIND_CAMERA, "camera"],
  [wire.CAPTURE_KIND_MICROPHONE, "microphone"],
] as const);

const CAMERA_FACINGS: ReadonlyMap<number, CameraFacing> = new Map([
  [wire.CAMERA_FACING_UNKNOWN, "unknown"],
  [wire.CAMERA_FACING_FRONT, "front"],
  [wire.CAMERA_FACING_BACK, "back"],
  [wire.CAMERA_FACING_EXTERNAL, "external"],
] as const);

const PERMISSIONS: ReadonlyMap<number, Permission> = new Map([
  [wire.PERMISSION_PROMPT, "prompt"],
  [wire.PERMISSION_GRANTED, "granted"],
  [wire.PERMISSION_DENIED, "denied"],
] as const);

function captureKindCode(kind: CaptureKind): number {
  for (const [code, word] of CAPTURE_KINDS) if (word === kind) return code;
  throw new Error(`kaya: a capture kind is "camera" or "microphone", not ${JSON.stringify(kind)}`);
}

/** A camera or microphone as the platform lists it. */
export type CaptureDevice = {
  readonly id: string;
  readonly name: string;
  readonly kind: CaptureKind;
  readonly facing: CameraFacing;
  readonly preferred: boolean;
};

/** A capture's readings as the core last published them; the format is
 * the one the platform chose, 0x0 at 0 with no camera running. */
export type CaptureReading = {
  readonly state: CaptureState;
  readonly failure: CaptureFailure | null;
  readonly interruption: CaptureInterruption | null;
  readonly width: number;
  readonly height: number;
  readonly frameRate: number;
};

/** One NV12 frame (video-range BT.601): the Y plane `yStride` bytes a
 * row, the interleaved UV plane at half resolution `uvStride` bytes a
 * row, its time on the capture's monotonic clock and the rotation that
 * stands it upright. Both planes are the worker's own copies. */
export type CaptureFrame = runtime.CaptureFrameRaw;

/** A capture's worker: the module that registers its frame and sample
 * callbacks (`kaya.onCaptureFrame`, `kaya.onCaptureSamples`), and the
 * app-thread handler for what it posts (`kaya.postToApp`), run as a
 * transaction there. */
export type CaptureWorker = {
  module: string | URL;
  onMessage?: (message: unknown) => void;
};

export type CaptureOptions = {
  /** A device's id from `kaya.captureDevices()`. */
  camera?: string;
  microphone?: string;
  /** The picture size wished for, met by the platform's nearest format. */
  size?: readonly [number, number];
  frameRate?: number;
  muted?: boolean;
  /** Every state the capture moves to, `failed` included. */
  onState?: (reading: CaptureReading) => void;
  /** The closed reason, and the platform's sentence, which no two word alike. */
  onFailed?: (failure: CaptureFailure, detail: string) => void;
  /** The sample callback fell this many ms behind the microphone. */
  onOverrun?: (behindMs: number) => void;
  worker?: CaptureWorker;
};

/** A capture (docs/capture-plan.md §2): at most one camera and one
 * microphone, with no place in the layout; `kaya.video(null, { capture })`
 * previews it. Its readings are the last occurrence the loop took; its
 * commands ride the ambient transaction. */
export class Capture {
  readonly id: number;
  private _reading: CaptureReading = { state: "idle", failure: null, interruption: null, width: 0, height: 0, frameRate: 0 };
  private _detail = "";
  private _worker: import("node:worker_threads").Worker | null = null;
  private _releasing = false;
  /** @internal */ _opts: CaptureOptions = {};

  /** @internal */
  constructor(id: number) {
    this.id = id;
  }

  get reading(): CaptureReading {
    return this._reading;
  }

  /** The platform's sentence beside a failure; no two word it alike. */
  get detail(): string {
    return this._detail;
  }

  private _prop(prop: number, value: wire.WireValue): void {
    records().push(wire.tx_set_capture_prop(this.id, prop, value));
  }

  /** The camera, by a device's id; null closes it and puts its indicator out. */
  setCamera(device: string | null): void {
    this._prop(wire.CPROP_CAMERA, device === null ? "" : textValue("a camera", device));
  }

  setMicrophone(device: string | null): void {
    this._prop(wire.CPROP_MICROPHONE, device === null ? "" : textValue("a microphone", device));
  }

  /** The picture size wished for, met by the platform's nearest format. */
  setSize(width: number, height: number): void {
    this._prop(wire.CPROP_WIDTH, Number(width));
    this._prop(wire.CPROP_HEIGHT, Number(height));
  }

  setFrameRate(rate: number): void {
    this._prop(wire.CPROP_FRAME_RATE, Number(rate));
  }

  /** The microphone stays open and delivers silence, as a call's mute. */
  setMuted(on: boolean): void {
    this._prop(wire.CPROP_MUTED, Boolean(on));
  }

  /** Open the devices, asking for each kind's permission still at prompt;
   * the answer is the capture's own state. */
  start(): void {
    records().push(wire.tx_capture_command(this.id, wire.CAPTURE_COMMAND_START));
  }

  stop(): void {
    records().push(wire.tx_capture_command(this.id, wire.CAPTURE_COMMAND_STOP));
  }

  /** Stop and forget the capture; its worker ends and its callbacks are
   * dropped with it, once the transaction commits. */
  release(): void {
    records().push(wire.tx_release_capture(this.id));
    journalOnce(this, () => {
      this._releasing = false;
    });
    this._releasing = true;
    queueMicrotask(() => {
      if (this._releasing) this._dropWorker();
    });
  }

  /** Run `worker.module` as this capture's worker, replacing the last;
   * null ends it. The module's callbacks run on KAYA'S CAPTURE THREAD'S
   * BEHALF, NOT ON THE APP THREAD: kaya's capture thread waits for each,
   * which holds no transaction and posts to touch the scene
   * (`kaya.postToApp`). The frame or chunk is the worker's own copy. */
  setWorker(worker: CaptureWorker | null): void {
    requireAppThread();
    this._dropWorker();
    if (worker === null) return;
    const w = runtime.spawnCaptureWorker(worker.module, this.id);
    const onMessage = worker.onMessage;
    w.on("message", (message: unknown) => {
      if (onMessage !== undefined) app().post(onMessage as Handler, message);
    });
    w.on("error", (err: unknown) => {
      console.error(err instanceof Error ? (err.stack ?? err.message) : String(err));
      console.error(`kaya: capture ${this.id}'s worker failed`);
    });
    this._worker = w;
  }

  /** @internal */
  _dropWorker(): void {
    runtime.captureDrop(this.id);
    const w = this._worker;
    this._worker = null;
    if (w !== null) void w.terminate();
  }

  /** @internal The mirror follows first, handler or none. */
  _absorb(kind: number, payload: unknown): void {
    if (kind !== wire.OCC_CAPTURE_CHANGED) return;
    const [state, failure, interruption, width, height, rate, detail] = payload as [number, number, number, number, number, number, string];
    this._reading = {
      state: known(CAPTURE_STATES, Number(state), "capture state"),
      failure: Number(failure) === wire.CAPTURE_FAILURE_NONE ? null : known(CAPTURE_FAILURES, Number(failure), "capture failure"),
      interruption: Number(interruption) === wire.CAPTURE_INTERRUPTION_NONE ? null : known(CAPTURE_INTERRUPTIONS, Number(interruption), "capture interruption"),
      width: Number(width),
      height: Number(height),
      frameRate: Number(rate),
    };
    this._detail = String(detail);
  }

  /** @internal */
  _handlers(kind: number, payload: unknown): [Handler, unknown[]][] {
    const o = this._opts;
    const out: [Handler, unknown[]][] = [];
    if (kind === wire.OCC_CAPTURE_CHANGED) {
      if (o.onState !== undefined) out.push([o.onState as Handler, [this._reading]]);
      if (this._reading.state === "failed" && this._reading.failure !== null && o.onFailed !== undefined) out.push([o.onFailed as Handler, [this._reading.failure, this._detail]]);
    } else if (kind === wire.OCC_CAPTURE_OVERRUN && o.onOverrun !== undefined) out.push([o.onOverrun as Handler, [Number(payload)]]);
    return out;
  }
}

/** A capture (docs/capture-plan.md §2), created in the ambient transaction. */
export function capture(opts: CaptureOptions = {}): Capture {
  const recs = records();
  const c = new Capture(app()._next("capture"));
  recs.push(wire.tx_create_capture(c.id));
  app()._captures.set(c.id, c);
  c._opts = opts;
  if (opts.camera !== undefined) c.setCamera(opts.camera);
  if (opts.microphone !== undefined) c.setMicrophone(opts.microphone);
  if (opts.size !== undefined) c.setSize(opts.size[0], opts.size[1]);
  if (opts.frameRate !== undefined) c.setFrameRate(opts.frameRate);
  if (opts.muted !== undefined) c.setMuted(opts.muted);
  if (opts.worker !== undefined) c.setWorker(opts.worker);
  return c;
}

/** Where a voice output plays (docs/capture-plan.md §5): "voice" on the
 * platform's voice path, "plain" where no echo canceller hears it,
 * "synthetic" the harness's own engine, "failed" not at all, "none" until
 * the platform opens it. */
export type VoiceRoute = "none" | "voice" | "plain" | "synthetic" | "failed";

const VOICE_ROUTES: ReadonlyMap<number, VoiceRoute> = new Map([
  [wire.VOICE_ROUTE_NONE, "none"],
  [wire.VOICE_ROUTE_VOICE, "voice"],
  [wire.VOICE_ROUTE_PLAIN, "plain"],
  [wire.VOICE_ROUTE_SYNTHETIC, "synthetic"],
  [wire.VOICE_ROUTE_FAILED, "failed"],
]);

/** Where a voice output's samples go, from any thread. */
export class VoiceWriter {
  readonly id: number;

  constructor(id: number) {
    this.id = id;
  }

  /** Queue 48 kHz mono s16 samples for the platform's voice path; past
   * 200 ms ahead of it the oldest are dropped. False once released. */
  write(samples: Int16Array): boolean {
    return runtime.voiceWrite(this.id, samples);
  }
}

/** A voice output (docs/capture-plan.md §5): it plays what its writer
 * writes on the platform's voice path, where its echo canceller hears it. */
export class Voice {
  _route: VoiceRoute = "none";
  _detail = "";
  _onRoute: ((route: VoiceRoute, detail: string) => void) | undefined;

  readonly id: number;

  constructor(id: number) {
    this.id = id;
  }

  /** The route as last heard: "none" until the platform opens it. */
  get route(): VoiceRoute {
    return this._route;
  }

  /** What the backend measured of the route. */
  get detail(): string {
    return this._detail;
  }

  /** The sample handle, for the thread the samples arrive on. */
  writer(): VoiceWriter {
    return new VoiceWriter(this.id);
  }

  /** Stop and forget the voice output; what it still holds is dropped. */
  release(): void {
    records().push(wire.tx_release_voice(this.id));
  }
}

/** A voice output, created in the ambient transaction; `onRoute(route,
 * detail)` hears the route the platform opened it on. */
export function voice(opts: { onRoute?: (route: VoiceRoute, detail: string) => void } = {}): Voice {
  const recs = records();
  const v = new Voice(app()._next("voice"));
  recs.push(wire.tx_create_voice(v.id));
  app()._voices.set(v.id, v);
  v._onRoute = opts.onRoute;
  return v;
}

export type SurfaceOptions = GrowOption & BleedOption & {
  fit?: Fit;
  /** The box's width:height, as a video view's. */
  aspect?: VideoOptions["aspect"];
};

/** A surface (docs/capture-plan.md §5): a rectangle showing the frames
 * `kaya.surfaceFrames(it)` submits, the last one kept; half their size until
 * laid out otherwise, 320x240 before the first. Live zone only. */
export function surface(opts: SurfaceOptions = {}): Widget {
  if (_tplDepth > 0) throw new Error("kaya: a surface shows frames submitted to a live widget, never a row's (docs/capture-plan.md §5)");
  const handle = widget(wire.KIND_SURFACE);
  if (opts.fit !== undefined) records().push(wire.tx_set_fit(handle.id, fitValue(opts.fit)));
  if (opts.aspect !== undefined) records().push(aspectRecord(handle.id, opts.aspect[0], opts.aspect[1]));
  setGrow(handle, opts);
  setBleed(handle, opts);
  return handle;
}

/** Where a surface's frames go, from any thread. */
export class SurfaceFrames {
  readonly id: number;

  constructor(id: number) {
    this.id = id;
  }

  /** Show `frame` (NV12, as a capture hands one) once the surface's display
   * clock next ticks, replacing any frame not yet shown; the planes are
   * copied before it returns. False when the surface is gone. */
  submit(frame: CaptureFrame): boolean {
    return runtime.surfaceSubmit(this.id, frame);
  }
}

/** A surface's frame handle. */
export function surfaceFrames(surface: Widget): SurfaceFrames {
  return new SurfaceFrames(surface.id);
}

/** Ask for a kind's permission before any capture starts; the answer
 * arrives through `kaya.onPermission`. */
export function requestPermission(kind: CaptureKind): void {
  records().push(wire.tx_request_permission(captureKindCode(kind)));
}

/** List the cameras and microphones now and whenever one comes or goes
 * (`kaya.onCaptureDevices`); false stops. */
export function watchCaptureDevices(on = true): void {
  records().push(wire.tx_watch_capture_devices(on ? 1 : 0));
}

/** A kind's permission as last heard: "prompt" until the platform says. */
export function permission(kind: CaptureKind): Permission {
  return app()._capturePermissions.get(kind) ?? "prompt";
}

/** The cameras and microphones as last listed. */
export function captureDevices(): readonly CaptureDevice[] {
  return app()._captureDevices;
}

/** The handler for a kind's permission moving or being asked about. */
export function onPermission(f: (kind: CaptureKind, permission: Permission) => void): void {
  app()._onPermission = f;
}

/** Ask for the installed font families, answered once by
 * `kaya.onFontFamilies` (docs/code-surface-plan.md M3). */
export function listFontFamilies(): void {
  records().push(wire.tx_list_font_families());
}

/** The handler for the installed font families: unique, in code-point
 * order, the names `.family()` takes. */
export function onFontFamilies(f: (families: readonly string[]) => void): void {
  app()._onFontFamilies = f;
}

/** Ask for one installed family's faces, answered once by
 * `kaya.onFontFaces` (docs/font-picker-plan.md §4.4). */
export function listFontFaces(family: string): void {
  records().push(wire.tx_list_font_faces(String(family)));
}

/** The handler for a family's faces: the family asked for and its faces,
 * sorted by weight, then upright first, then width; none when the family is
 * not installed. */
export function onFontFaces(f: (family: string, faces: readonly FontFace[]) => void): void {
  app()._onFontFaces = f;
}

/** The handler for the device list, as watching starts and whenever it
 * changes. */
export function onCaptureDevices(f: (devices: readonly CaptureDevice[]) => void): void {
  app()._onCaptureDevices = f;
}

function captureCallback<A extends unknown[]>(what: string, f: (...args: A) => void): (...args: A) => void {
  return (...args: A) => {
    try {
      f(...args);
    } catch (err) {
      console.error(err instanceof Error ? (err.stack ?? err.message) : String(err));
      const why = err instanceof Error ? err.message : String(err);
      console.error(`kaya: capture ${runtime.CAPTURE_WORKER_OF}'s ${what} callback raised: ${why}; the capture keeps running`);
    }
  };
}

/** IN A CAPTURE WORKER: run `f(frame)` for each frame of the worker's
 * capture, on kaya's capture thread's behalf, NOT THE APP THREAD — the
 * capture thread waits for it, and the next frame is dropped while it
 * runs (docs/capture-plan.md §4). It holds no transaction: to touch the
 * scene, `kaya.postToApp`. The frame is `f`'s own copy, safe to keep.
 * null stops. */
export function onCaptureFrame(f: ((frame: CaptureFrame) => void) | null): void {
  runtime.captureListen(0, f === null ? null : captureCallback("frame", f));
}

/** IN A CAPTURE WORKER: run `f(chunk, timestampNs)` for every 10 ms of the
 * capture's microphone: 480 samples of 48 kHz mono s16 (`f`'s own copy)
 * and the first one's time on the capture's clock, none dropped; a
 * callback slower than the microphone is told through `onOverrun`. It
 * holds no transaction: to touch the scene, `kaya.postToApp`. */
export function onCaptureSamples(f: ((chunk: Int16Array, timestampNs: bigint) => void) | null): void {
  runtime.captureListen(1, f === null ? null : captureCallback("sample", f));
}

/** IN A CAPTURE WORKER: hand `message` (structured-cloned) to the
 * capture's `onMessage`, which runs it as a transaction on the app
 * thread. */
export function postToApp(message: unknown): void {
  runtime.postToApp(message);
}

export class App {
  private readonly _counters: Record<string, number> = { signal: 0, widget: 0, collection: 0, alert: 0, menu_item: 0, file_dialog: 0, clipboard: 0, link_route: 0, player: 0, reader: 0, read: 0, image: 0, capture: 0, voice: 0 };
  /** @internal */ readonly _widgetHandlers = new Map<string, Handler>();
  /** @internal */ readonly _nodeHandlers = new Map<string, Handler>();
  /** @internal */ readonly _nodeOwners = new Map<number, Collection<unknown, unknown>>();
  /** @internal */ readonly _itemCatalogs = new Map<number, ContextCatalog>();
  /** @internal */ readonly _alertHandlers = new Map<number, (choice: AlertChoice) => void>();
  /** @internal One-shot, keyed by the GUEST's notification id (the
   * alert's grammar; many may be live at once). */
  readonly _notificationHandlers = new Map<number, (outcome: NotificationOutcome) => void>();
  /** @internal */
  readonly _toastHandlers = new Map<number, (outcome: ToastOutcome) => void>();
  /** @internal NOT one-shot, and not keyed at all: the process-level
   * handler for a result whose id has none above
   * (docs/tasks-s9-plan.md R1). A relaunched process never called
   * showNotification. */
  _notificationActivation: ((notification: number, outcome: NotificationOutcome) => void) | undefined;
  /** @internal PROCESS-LEVEL like the one above: a leftover backup arrives
   * before the app could have asked for anything (RD15 B). */
  _backupLeft: ((backup: LeftoverBackup) => void) | undefined;
  /** @internal NOT one-shot either: a route declared by link() answers
   * every URL that matches it, for the life of the process
   * (docs/app-links-plan.md §4), and the core owns the pattern table —
   * nothing is kept here but the handler. */
  readonly _linkHandlers = new Map<number, (params: Record<string, string>) => void>();
  /** @internal link() may be called before the first transaction, so its
   * record waits here for one — ship() drains it head-first, and it
   * never opens the implicit transaction (docs/app-links-plan.md §4). */
  readonly _pendingRecords: Uint8Array[] = [];
  /** @internal */ readonly _fileDialogHandlers = new Map<number, (files: PickedFile[]) => void>();
  /** @internal */ readonly _fontDialogHandlers = new Map<number, (choice: FontChoice | null) => void>();
  /** @internal */ readonly _clipboardHandlers = new Map<number, (clip: Clip | null) => void>();
  /** @internal */ readonly _menuHandlers = new Map<string, Handler>();
  /** @internal */ readonly _entryPopped = new Map<number, () => void>();
  /** @internal */ readonly _backRequested = new Map<number, () => void>();
  /** @internal */ readonly _sheetDismissed = new Map<number, () => void>();
  /** @internal */ readonly _dismissRequested = new Map<number, () => void>();
  /** @internal */ readonly _sectionSelected = new Map<number, () => void>();
  /** @internal Per document and per window (docs/doctabs-plan.md §2.3). */
  readonly _documentSelected = new Map<number, () => void>();
  /** @internal */ readonly _documentCloseRequested = new Map<number, () => void>();
  /** @internal */ readonly _documentClosed = new Map<number, () => void>();
  /** @internal */ readonly _documentMoved = new Map<number, (window: number, index: number) => void>();
  /** @internal */ readonly _newDocument = new Map<number, () => void>();
  /** @internal */ readonly _documentsCloseRequested = new Map<number, (documents: number[]) => void>();
  /** @internal */ readonly _documentsDetached = new Map<number, (window: number, documents: number[]) => void>();
  /** @internal */ readonly _closeRequested = new Map<number, () => void>();
  /** @internal */ readonly _windowClosed = new Map<number, () => void>();
  /** @internal NOT one-shot (docs/fullscreen-plan.md). */
  readonly _fullscreenChanged = new Map<number, (on: boolean) => void>();
  /** @internal */ readonly _undone = new Map<number, (label: string, delta: UndoDelta) => void>();
  /** @internal */ readonly _redone = new Map<number, (label: string, delta: UndoDelta) => void>();
  /** @internal */ readonly _collections = new Map<number, Collection<unknown, unknown>>();
  /** @internal */ readonly _signals = new Map<number, Signal<unknown>>();
  /** @internal */ readonly _drawHandlers = new Map<number, [Widget, (d: Draw, size: Size, time: number) => void]>();
  /** @internal The rich mirror, by LIVE widget id
   * (docs/rich-text-plan.md R1). Outside the rollback journal, as the
   * Rust binding's is: an edge the widget and the core have taken is not
   * the app's to undo. */
  readonly _documents = new Map<number, Document>();
  /** @internal Template node -> [collection, field index] per bound
   * `document`, so a stamped copy's act folds into its row (§19). */
  readonly _documentBinds = new Map<number, [Collection<unknown, unknown>, number]>();
  /** @internal The players' mirrors, by id (docs/media-plan.md §2),
   * outside the rollback journal as the Rust binding's are. */
  readonly _players = new Map<number, Player>();
  /** @internal */ _sessionAction: ((action: SessionAction, atMs: number) => void) | undefined;
  /** @internal */ readonly _readerBook = new ReaderBook();
  /** @internal The captures' mirrors, as the players' are. */
  readonly _captures = new Map<number, Capture>();
  readonly _voices = new Map<number, Voice>();
  /** @internal */ readonly _capturePermissions = new Map<CaptureKind, Permission>();
  /** @internal */ _captureDevices: readonly CaptureDevice[] = [];
  /** @internal */ _onPermission: ((kind: CaptureKind, permission: Permission) => void) | undefined;
  /** @internal */ _onCaptureDevices: ((devices: readonly CaptureDevice[]) => void) | undefined;
  /** @internal */ _onFontFamilies: ((families: readonly string[]) => void) | undefined;
  /** @internal */ _onFontFaces: ((family: string, faces: readonly FontFace[]) => void) | undefined;
  private _posted: [Handler, unknown[]][] = [];
  private _drainScheduled = false;
  private _shutdown: (() => void) | null = null;

  constructor() {
    if (!runtime.IS_APP_THREAD) throw new Error("kaya: the App is created on the app thread — the worker the entry module runs in");
    _app = this;
  }

  /** @internal */
  _next(space: string): number {
    const n = (this._counters[space] ?? 0) + 1;
    this._counters[space] = n;
    return n;
  }

  /** @internal `count` ids in a row from `space`, answering the first —
   * the one the next id would have been when `count` is 0. */
  _reserve(space: string, count: number): number {
    const first = (this._counters[space] ?? 0) + 1;
    this._counters[space] = first - 1 + count;
    return first;
  }

  /** @internal */
  _register(handle: Handle, kind: number, fn: Handler): void {
    // THE ROW HANDLE'S OWNER: the innermost For open at registration. A
    // catalog item registered live learns its owner at the attach
    // (contextMenu).
    const owner = _forCollections[_forCollections.length - 1];
    if (owner !== undefined) this._nodeOwners.set(handle.id, owner);
    (handle instanceof Widget && handle.isNode ? this._nodeHandlers : this._widgetHandlers).set(menuKey(kind, handle.id), fn);
  }

  /** @internal The row a stamped occurrence names, as a handle — or the
   * bare keys when no collection owns the registration. THE ID SPACE IS
   * A PARAMETER: menu items are counted apart from widgets and nodes, so
   * a bare id is ambiguous and a menu item whose number equals a stamped
   * node's would answer with THAT node's collection. */
  _rowArgs(ident: number, keys: readonly Key[], menu = false): unknown[] {
    const owner = (menu ? this._itemCatalogs.get(ident)?._owner : this._nodeOwners.get(ident)) ?? null;
    if (owner === null || keys.length === 0) return [...keys];
    return [rowHandle(owner, keys)];
  }

  /** @internal The registration half of `canvas({onDraw})`/`({onTick})`.
   * THE HANDLER IS WIDENED HERE: a TICK canvas is a REDRAW canvas too, so
   * the answer path has ONE call shape (docs/canvas-plan.md, "WIDEN THE
   * HANDLER AT REGISTRATION"). */
  _registerDraw(handle: Widget, policy: number, fn: ((d: Draw, size: Size) => void) | ((d: Draw, size: Size, time: number) => void)): void {
    const widened = policy === wire.SIZE_POLICY_REDRAW ? (d: Draw, size: Size, _time: number) => (fn as (d: Draw, size: Size) => void)(d, size) : (fn as (d: Draw, size: Size, time: number) => void);
    this._drawHandlers.set(handle.id, [handle, widened]);
  }

  /** ANSWER ONE CANVAS ASK: draw at the size the core assigned and submit
   * that drawing, inside a transaction this binding opens; the ask never
   * reaches the app (docs/canvas-plan.md §3.2.1). */
  private _answerCanvas(ident: number, kind: number, values: wire.Decoded[]): void {
    const seat = this._drawHandlers.get(ident);
    if (seat === undefined) return;
    const [handle, fn] = seat;
    const size: Size = [Number(values[0]), Number(values[1])];
    const time = kind === wire.OCC_TICK ? Number(values[2]) : 0;
    this._dispatch(() => {
      _canvasViewboxes.set(ident, size);
      handle.draw((d) => fn(d, size, time));
    });
  }

  private _registerHistory(windowId: number, onUndone?: (label: string, delta: UndoDelta) => void, onRedone?: (label: string, delta: UndoDelta) => void): void {
    if (onUndone !== undefined) this._undone.set(windowId, onUndone);
    if (onRedone !== undefined) this._redone.set(windowId, onRedone);
  }

  private _registerDocuments(windowId: number, opts: WindowOptions): void {
    if (opts.onNewDocument !== undefined) this._newDocument.set(windowId, opts.onNewDocument);
    if (opts.onDocumentsCloseRequested !== undefined) this._documentsCloseRequested.set(windowId, opts.onDocumentsCloseRequested);
    if (opts.onDocumentsDetached !== undefined) this._documentsDetached.set(windowId, opts.onDocumentsDetached);
  }

  /** An auxiliary surface's scene scope: the single top-level container
   * mounts INTO IT on exit. Capability-gated. */
  createWindow<T>(windowId: number, opts: WindowOptions, body: () => T): T {
    if (opts.onCloseRequested !== undefined) this._closeRequested.set(windowId, opts.onCloseRequested);
    if (opts.onClosed !== undefined) this._windowClosed.set(windowId, opts.onClosed);
    if (opts.onFullscreenChanged !== undefined) this._fullscreenChanged.set(windowId, opts.onFullscreenChanged);
    this._registerHistory(windowId, opts.onUndone, opts.onRedone);
    this._registerDocuments(windowId, opts);
    if (opts.restore !== undefined) runtime.sessionRestore(1, opts.restore, windowId);
    return runScope<T>("window", body, windowId, () => {
      records().push(wire.tx_create_window(windowId));
      windowProps(windowId, opts);
    });
  }

  /** The scene scope: an ambient transaction whose single top-level
   * container mounts into the window on exit. THE LIVE SPELLING IS THIS
   * SAME CONSTRUCT, CALLED WITHOUT A BODY inside a handler:
   * `app.window({dirty: true})`. onUndone(label, delta) fires per undo
   * routed at this surface, and never retires. */
  window<T>(opts: WindowOptions, body: () => T): T;
  window<T>(body: () => T): T;
  window(opts: WindowOptions): void;
  window<T>(a: WindowOptions | (() => T), b?: () => T): T | undefined {
    const [opts, body] = optsAndOptionalBody<WindowOptions, void, T>(a, b);
    const windowId = opts.windowId ?? 0;
    if (opts.onCloseRequested !== undefined) this._closeRequested.set(windowId, opts.onCloseRequested);
    if (opts.onClosed !== undefined) this._windowClosed.set(windowId, opts.onClosed);
    if (opts.onFullscreenChanged !== undefined) this._fullscreenChanged.set(windowId, opts.onFullscreenChanged);
    this._registerHistory(windowId, opts.onUndone, opts.onRedone);
    this._registerDocuments(windowId, opts);
    if (_tx !== null) {
      // THE LIVE FORM: a transaction is already open, so the props join
      // it here and there is nothing to enter.
      if (body !== undefined) {
        throw new Error(
          "kaya: the window construct's props are already in this transaction — inside a handler (or app.build) the construct is a PLAIN CALL, app.window({dirty: true}). The body form is the scene scope: it opens a transaction of its own and mounts a root, which a handler must not do.",
        );
      }
      requireAppThread();
      windowProps(windowId, opts);
      return undefined;
    }
    const open = (): void => windowProps(windowId, opts);
    return body === undefined
      ? runScope("window", undefined, windowId, open)
      : runScope<T>("window", body, windowId, open);
  }

  /** An ambient transaction without the mount — for mutations outside
   * handlers. */
  build<T>(body: () => T): T {
    return runScope<T>("build", body, 0, () => {});
  }

  /** A navigation entry's scene scope (DESIGN.md, Navigation): push_entry
   * plus the entry's props, and the single top-level container mounts
   * INTO IT on exit. Nests inside a handler's transaction. `window` is the
   * surface whose stack it joins, a section's id inside that section. */
  pushEntry<T>(entryId: number, opts: EntryOptions, body: () => T): T {
    return runScope<T>("push", body, entryId, () => {
      records().push(wire.tx_push_entry(opts.window ?? 0, entryId));
      if (opts.title !== undefined) records().push(wire.tx_set_entry_title(entryId, String(opts.title)));
      if (opts.interceptBack !== undefined) records().push(wire.tx_set_entry_intercept_back(entryId, Boolean(opts.interceptBack)));
      if (opts.onPopped !== undefined) this._entryPopped.set(entryId, opts.onPopped);
      if (opts.onBack !== undefined) this._backRequested.set(entryId, opts.onBack);
    });
  }

  /** A sheet's scene scope (docs/sheet-plan.md): present_sheet plus the
   * sheet's props, and the body's root mounts INTO IT on exit, which
   * presents it. `parent` is the window (0, the primary) or LIVE SHEET it
   * opens over; `detent` is REFUSED HERE if it is not in the vocabulary.
   * onDismissed fires when the user's cancel path closes it natively (a
   * programmatic dismissSheet does not) and retires with the one
   * dismissal; onDismissRequested fires per cancel while interceptDismiss
   * is armed, with nothing gone. Nests inside a handler's transaction. */
  sheet<T>(sheetId: number, opts: SheetOptions, body: () => T): T {
    const detent = opts.detent === undefined ? null : detentValue(opts.detent);
    const parent = opts.parent ?? 0;
    return runScope<T>("sheet", body, sheetId, () => {
      records().push(wire.tx_present_sheet(parent, sheetId));
      if (opts.title !== undefined) records().push(wire.tx_set_sheet_title(sheetId, String(opts.title)));
      if (opts.interceptDismiss !== undefined) records().push(wire.tx_set_sheet_intercept_dismiss(sheetId, Boolean(opts.interceptDismiss)));
      if (detent !== null) records().push(wire.tx_set_sheet_detent(sheetId, detent));
      if (opts.onDismissed !== undefined) this._sheetDismissed.set(sheetId, opts.onDismissed);
      if (opts.onDismissRequested !== undefined) this._dismissRequested.set(sheetId, opts.onDismissRequested);
    });
  }

  /** A window's DOCK scope (docs/styling-pass-plan.md Y8): the surface
   * under every pane and above a phone's tab bar, and the body's root
   * mounts INTO IT on exit, its value coming back out. Dock ids are
   * guest-allocated in the shared surface namespace; one per window,
   * `window` the primary (0) unless given. A dock whose root holds no
   * widget collapses. Nests inside the window's scene scope. `player` is
   * the player the dock shows (docs/media-player-plan.md M17). */
  dock<T = void>(dockId: number, optsOrBody: DockOptions | (() => T), body?: () => T): T {
    const [opts, run] = typeof optsOrBody === "function" ? [{} as DockOptions, optsOrBody] : [optsOrBody, body];
    if (run === undefined) throw new TypeError("kaya: dock(id, opts, body) declares the dock's root in its body");
    const host = opts.window ?? 0;
    const shown = opts.player;
    if (shown !== undefined && !(shown instanceof Player)) throw new TypeError("kaya: dock's player takes a kaya.Player");
    return runScope<T>("dock", run, dockId, () => {
      records().push(wire.tx_attach_dock(host, dockId));
      if (shown !== undefined) records().push(wire.tx_set_dock_player(dockId, shown.id));
    });
  }

  /** A section's scene scope (DESIGN.md, Sections): add_section plus the
   * section's props, and the body's root mounts INTO IT on exit.
   * `symbol` is REFUSED HERE, at the call, if it is not in the vocabulary. */
  addSection<T>(sectionId: number, opts: SectionOptions, body: () => T): T {
    const symbol = opts.symbol === undefined ? null : symbolValue(opts.symbol);
    const host = opts.window ?? 0;
    return runScope<T>("section", body, sectionId, () => {
      records().push(wire.tx_add_section(host, sectionId));
      if (opts.title !== undefined) records().push(wire.tx_set_section_title(sectionId, String(opts.title)));
      if (symbol !== null) records().push(wire.tx_set_section_symbol(sectionId, symbol));
      if (opts.badge !== undefined) {
        if (opts.badge instanceof Signal) records().push(wire.tx_bind_section_badge(sectionId, opts.badge.id));
        else records().push(wire.tx_set_section_badge(sectionId, opts.badge));
      }
      if (opts.onSelected !== undefined) this._sectionSelected.set(sectionId, opts.onSelected);
    });
  }

  /** A document's scene scope (docs/doctabs-plan.md §2): add_document
   * plus its props, and the body's root mounts INTO IT on exit. Document
   * ids are guest-allocated in the shared surface namespace; the first a
   * window gets is active. Nests inside a handler's transaction. */
  addDocument<T>(documentId: number, opts: DocumentOptions, body: () => T): T {
    const props: [DocumentPropName, unknown][] = [["title", opts.title], ["tooltip", opts.tooltip], ["dirty", opts.dirty], ["interceptClose", opts.interceptClose]];
    const recs = [wire.tx_add_document(opts.window ?? 0, documentId)];
    for (const [prop, value] of props) if (value !== undefined) recs.push(documentPropRecord(documentId, prop, value));
    if (opts.onSelected !== undefined) this._documentSelected.set(documentId, opts.onSelected);
    if (opts.onCloseRequested !== undefined) this._documentCloseRequested.set(documentId, opts.onCloseRequested);
    if (opts.onClosed !== undefined) this._documentClosed.set(documentId, opts.onClosed);
    if (opts.onMoved !== undefined) this._documentMoved.set(documentId, opts.onMoved);
    if (opts.restore !== undefined) runtime.sessionRestore(2, opts.restore, documentId);
    return runScope<T>("document", body, documentId, () => {
      records().push(...recs);
    });
  }

  /** A window's shared region (docs/doctabs-plan.md §1.7): a surface every
   * document of the window shares, at `edge`; the body's root mounts INTO
   * IT on exit. One per edge, after a document. */
  addRegion<T>(regionId: number, edge: RegionEdgeName, optsOrBody: { window?: number } | (() => T), body?: () => T): T {
    const [opts, run] = typeof optsOrBody === "function" ? [{} as { window?: number }, optsOrBody] : [optsOrBody, body];
    if (run === undefined) throw new TypeError("kaya: addRegion(id, edge, opts, body) declares the region's root in its body");
    const value = vocab(REGION_EDGE_NAMES, "edge", edge, '"leading"');
    return runScope<T>("document", run, regionId, () => {
      records().push(wire.tx_add_region(opts.window ?? 0, regionId, value));
    });
  }

  /** A top-level menu in the window's command catalog — the menubar rides
   * the window construct. Returns the retained handle, which
   * `.append(body)` reopens at any time. */
  menu<T = void>(label: string | Signal<string>, optsOrBody: BarMenuOptions | ((menu: MenuItem) => T), body?: (menu: MenuItem) => T): T {
    const [opts, run] = optsAndBody<BarMenuOptions, MenuItem, T>(optsOrBody, body);
    const it = menuCreate(wire.MENU_KIND_MENU, label);
    records().push(wire.tx_menubar_append(opts.window ?? 0, it.id));
    if (opts.enabled !== undefined) it.enabled(opts.enabled);
    if (opts.icon !== undefined) it.icon(opts.icon);
    if (opts.symbol !== undefined) it.symbol(opts.symbol);
    return new MenuScope(["item", it.id], true).run(run, it);
  }

  /** A BAR-LEVEL radio group, declaring only kaya.option children. */
  radioGroup<T = void>(label: string | Signal<string>, optsOrBody: BarRadioGroupOptions | ((group: MenuItem) => T), body?: (group: MenuItem) => T): T {
    const [opts, run] = optsAndBody<BarRadioGroupOptions, MenuItem, T>(optsOrBody, body);
    const it = menuCreate(wire.MENU_KIND_RADIO_GROUP, label);
    records().push(wire.tx_menubar_append(opts.window ?? 0, it.id));
    if (opts.enabled !== undefined) it.enabled(opts.enabled);
    if (opts.icon !== undefined) it.icon(opts.icon);
    if (opts.symbol !== undefined) it.symbol(opts.symbol);
    if (opts.onSelect !== undefined) this._menuHandlers.set(menuKey(wire.OCC_MENU_VALUE_CHANGED, it.id), opts.onSelect);
    const value = opts.value;
    return new MenuScope(["item", it.id], true, value !== undefined ? () => it.value(value) : null).run(run, it);
  }

  /** One handler dispatch, INSIDE an ambient transaction the runtime
   * opens; commits atomically on return. An exception crossing the build
   * boundary — which rolled the mirrors back and dropped the records — is
   * logged, and the loop moves on. An ASYNC handler's transaction ends
   * at its first await: what it returns is watched only to log a
   * rejection. */
  private _dispatch(handler: (...args: unknown[]) => unknown, ...args: unknown[]): void {
    try {
      let result: unknown;
      this.build(() => {
        result = handler(...args);
      });
      if (result !== null && typeof result === "object" && typeof (result as { then?: unknown }).then === "function") {
        (result as Promise<unknown>).then(undefined, (err: unknown) => {
          console.error(err instanceof Error ? (err.stack ?? err.message) : String(err));
          console.error(
            "kaya: an async handler rejected — its transaction committed at its first await, and " +
              "the continuation's writes before the throw stand (docs/js-plan.md §4)",
          );
        });
      }
    } catch (err) {
      console.error(err instanceof Error ? (err.stack ?? err.message) : String(err));
      console.error("kaya: handler threw (transaction rolled back)");
    }
  }

  /* post(), below, runs fn as a transaction on the app thread after
     whatever is running now, never nested — the way an async
     continuation gets back into a transaction. */
  /** Commit what this continuation has written and go on in a new
   * transaction: `await app.commit()`. Inside a handler the handler's own
   * transaction commits when its synchronous part returns, so this only
   * has to flush an implicit one. */
  commit(): Promise<void> {
    commitImplicit();
    return Promise.resolve();
  }

  post(fn: Handler, ...args: unknown[]): void {
    this._posted.push([fn, args]);
    if (!this._drainScheduled) {
      this._drainScheduled = true;
      setImmediate(() => this._drainPosted());
    }
  }

  /** Fold an undo's payload into the collection mirrors and the signal
   * cache — the rollback journal in reverse, core-authoritative. BEFORE
   * THE HANDLER AND WITHOUT ONE. No derived recompute, deliberately: the
   * derived write rode the same transaction as its cause and the core
   * restored it (bindings/python/kaya/__init__.py, _absorb_undo). */
  private _absorbUndo(delta: UndoDelta): void {
    for (const { signal, value } of delta.signals) if (signal !== null) signal._mirror = value;
    for (const { collection, path, key, state } of delta.entries) {
      if (collection === null) continue;
      const pk = pathKey(path);
      let table = collection._instances.get(pk);
      if (table === undefined) {
        table = new Map();
        collection._instances.set(pk, table);
      }
      if (state === null) {
        table.delete(key);
        const prefix = [...path, key];
        for (const child of collection._children) child._purge(prefix);
        continue;
      }
      table.set(key, collection._decode(state.variant, state.fields, table.get(key)));
    }
    for (const { collection, path, keys } of delta.orders) {
      const table = collection?._instances.get(pathKey(path));
      if (table === undefined) continue;
      const named = new Set(keys);
      for (const key of [...keys, ...[...table.keys()].filter((k) => !named.has(k as Key))]) {
        if (table.has(key)) {
          const value = table.get(key);
          table.delete(key);
          table.set(key, value);
        }
      }
    }
  }

  // The rich mirror's three doors (docs/rich-text-plan.md R1): the
  // widget's own deltas, folded by the core's rules
  // (crates/kaya/src/app.rs, absorbEdit/absorbFormat), and the seed a
  // setDocument write leaves.

  /** @internal */
  _document(widget: number): Document {
    const doc = this._documents.get(widget);
    return doc === undefined ? new Document() : new Document(doc.text, doc.runs, doc.extra);
  }

  /** @internal */
  _seedDocument(widget: number, document: Document): void {
    this._documents.set(widget, new Document(document.text, document.runs, document.extra));
  }

  /** @internal The mirror lives while `rich` is on, as the core's does. */
  _mirrorRich(widget: number, on: boolean): void {
    if (!on) this._documents.delete(widget);
    else if (!this._documents.has(widget)) this._documents.set(widget, new Document(plainText(widget)));
  }

  /** @internal A plain write on a rich widget is a whole document with no
   * runs, as the core folds it (docs/traps.md, the binding's document after
   * set_text). */
  _mirrorText(widget: number, text: string): void {
    const doc = this._documents.get(widget);
    if (doc !== undefined && doc.text !== text) this._documents.set(widget, new Document(text));
  }

  /** @internal */
  _absorbEdit(widget: number, range: Span, inserted: string, runs: readonly Run[]): void {
    foldEdit(this._mirrorDocument(widget), range, inserted, runs);
  }

  /** @internal */
  private _mirrorDocument(widget: number): Document {
    let doc = this._documents.get(widget);
    if (doc === undefined) {
      doc = new Document();
      this._documents.set(widget, doc);
    }
    return doc;
  }

  /** @internal A stamped copy's edit or format act reaches its ROW's
   * Document field (docs/rich-text-plan.md §19): the node was bound to
   * (collection, field) by the template textarea's `document`, and the
   * occurrence's keys name the row. A row that is gone has no field to
   * fold into, and that is not a fault. */
  private _foldRowDocument(node: number, keys: readonly Key[], fold: (doc: Document) => void): void {
    const bind = this._documentBinds.get(node);
    if (bind === undefined) return;
    const [coll, index] = bind;
    const table = coll._instances.get(pathKey(keys.slice(0, -1)));
    if (table === undefined) return;
    const entry = table.get(keys[keys.length - 1]!);
    if (entry === undefined) return;
    const [, spec] = coll._variantFor(entry);
    const name = spec.names[index];
    if (name === undefined) return;
    const held = (entry as Record<string, unknown>)[name];
    const doc = held instanceof Document ? held : new Document();
    fold(doc);
    (entry as Record<string, unknown>)[name] = doc;
  }

  /** @internal A ranged act's range in the fold's text: a paragraph
   * attribute covers the whole paragraphs it touches, as the core snaps it
   * (docs/rich-text-plan.md §17, docs/rich-document-plan.md §11). */
  _rangedActBounds(widget: number, span: Span, name: string): Span {
    if (!isParagraphAttr(name)) return span;
    const data = Buffer.from(this._documents.get(widget)?.text ?? "", "utf8");
    const from = Math.min(span[0], data.length);
    const to = Math.min(span[1], data.length);
    const at = data.subarray(to).indexOf(0x0a);
    return [data.subarray(0, from).lastIndexOf(0x0a) + 1, at < 0 ? data.length : to + at];
  }

  /** @internal */
  _absorbFormat(widget: number, range: Span, name: string, value: string | null): void {
    foldFormat(this._mirrorDocument(widget), range, name, value);
  }

  /** Run everything posted, each as its own transaction, in order. The
   * batch is taken BEFORE any of it runs, so a callable that posts again
   * lands in the NEXT batch. */
  private _drainPosted(): void {
    this._drainScheduled = false;
    const batch = this._posted;
    this._posted = [];
    for (const [fn, args] of batch) this._dispatch(fn, ...args);
  }

  /** @internal The handlers one reader or image occurrence reaches. AFTER
   * A CANCEL OR A CLOSE THE APP HEARS ONLY THE END: an abandoned read's
   * answers are dropped, and the images they carried go back with the next
   * commit, since the app never learned their ids. */
  _readerAnswer(kind: number, ident: number, payload: wire.Decoded[]): [Handler, unknown[]][] {
    const book = this._readerBook;
    if (kind === wire.OCC_IMAGE_LOADED) {
      const seat = book.loads.get(ident);
      book.loads.delete(ident);
      const [width, height, failure, detail] = payload;
      if (Number(failure) === wire.MEDIA_FAILURE_NONE) return seat?.onLoaded === undefined ? [] : [[seat.onLoaded as Handler, [Number(width), Number(height)]]];
      return seat?.onFailed === undefined ? [] : [[seat.onFailed as Handler, [known(MEDIA_FAILURES, Number(failure), "media failure"), String(detail)]]];
    }
    const read = Number(payload[0]);
    if (kind === wire.OCC_READER_DONE && book.inFlight.get(ident) === read) book.inFlight.delete(ident);
    if (book.abandoned.has(read)) {
      if (kind === wire.OCC_READER_FRAME) this._pendingRecords.push(wire.tx_release_image(Number(payload[1])));
      if (kind !== wire.OCC_READER_DONE) return [];
      book.abandoned.delete(read);
    }
    const seat = book.reads.get(read);
    if (kind === wire.OCC_READER_DONE) book.reads.delete(read);
    if (seat === undefined) return [];
    if (kind === wire.OCC_READER_FRAME) {
      const [, image, index, width, height, requested, actual] = payload.map(Number) as number[];
      const frame: Frame = { index: index!, requestedMs: requested!, actualMs: actual!, image: new Image(image!), width: width!, height: height! };
      return seat.onFrame === undefined ? [] : [[seat.onFrame as Handler, [frame]]];
    }
    if (kind === wire.OCC_READER_PROGRESS) return seat.onProgress === undefined ? [] : [[seat.onProgress as Handler, [Number(payload[1]), Number(payload[2])]]];
    if (kind === wire.OCC_READER_PEAKS) {
      if (seat.onPeaks === undefined) return [];
      const [, rate, perPair, channels] = payload.map(Number) as number[];
      return [[seat.onPeaks as Handler, [new Peaks(rate!, perPair!, channels!, runtime.readerPeaks(ident, read))]]];
    }
    const [, outcome, failure, detail] = payload;
    const end: ReadOutcome =
      Number(outcome) === wire.READ_OUTCOME_FAILED
        ? { status: "failed", failure: known(MEDIA_FAILURES, Number(failure), "media failure"), detail: String(detail) }
        : { status: Number(outcome) === wire.READ_OUTCOME_CANCELLED ? "cancelled" : "completed" };
    return seat.onDone === undefined ? [] : [[seat.onDone as Handler, [end]]];
  }

  private _onOccurrence(occ: wire.Occurrence): void {
    // Posted work first, then the ring: whatever brought this thread
    // back, it looks here before anywhere else.
    this._drainPosted();
    const { kind, keys, payload } = occ;
    const ident = occ.id as number;
    if (kind === wire.OCC_CLOSE_REQUESTED) {
      const handler = this._closeRequested.get(ident);
      if (handler !== undefined) this._dispatch(handler);
      return;
    }
    if (kind === wire.OCC_WINDOW_CLOSED) {
      this._closeRequested.delete(ident);
      const handler = this._windowClosed.get(ident);
      this._windowClosed.delete(ident);
      if (handler !== undefined) this._dispatch(handler);
      return;
    }
    if (kind === wire.OCC_ENTRY_POPPED) {
      this._backRequested.delete(ident);
      const handler = this._entryPopped.get(ident);
      this._entryPopped.delete(ident);
      if (handler !== undefined) this._dispatch(handler);
      return;
    }
    if (kind === wire.OCC_FULLSCREEN_CHANGED) {
      const handler = this._fullscreenChanged.get(ident);
      if (handler !== undefined) this._dispatch(handler as Handler, payload === true);
      return;
    }
    if (kind === wire.OCC_SECTION_SELECTED) {
      const handler = this._sectionSelected.get(ident);
      if (handler !== undefined) this._dispatch(handler);
      return;
    }
    if (kind === wire.OCC_DOCUMENT_SELECTED || kind === wire.OCC_DOCUMENT_CLOSE_REQUESTED || kind === wire.OCC_NEW_DOCUMENT_REQUESTED) {
      // NOT one-shot: ident is the document, or the window for the "+".
      const table = kind === wire.OCC_DOCUMENT_SELECTED ? this._documentSelected : kind === wire.OCC_DOCUMENT_CLOSE_REQUESTED ? this._documentCloseRequested : this._newDocument;
      const handler = table.get(ident);
      if (handler !== undefined) this._dispatch(handler);
      return;
    }
    if (kind === wire.OCC_DOCUMENT_CLOSED) {
      // One-shot: the document is gone; its registrations retire.
      this._documentSelected.delete(ident);
      this._documentCloseRequested.delete(ident);
      this._documentMoved.delete(ident);
      const handler = this._documentClosed.get(ident);
      this._documentClosed.delete(ident);
      if (handler !== undefined) this._dispatch(handler);
      return;
    }
    if (kind === wire.OCC_DOCUMENT_MOVED) {
      const tail = payload as wire.Decoded[];
      const handler = this._documentMoved.get(ident);
      if (handler !== undefined) this._dispatch(handler as Handler, Number(tail[0]), Number(tail[1]));
      return;
    }
    if (kind === wire.OCC_DOCUMENTS_CLOSE_REQUESTED) {
      const tail = payload as wire.Decoded[];
      const handler = this._documentsCloseRequested.get(ident);
      if (handler !== undefined) this._dispatch(handler as Handler, tail.slice(1).map(Number));
      return;
    }
    if (kind === wire.OCC_DOCUMENTS_DETACHED) {
      const tail = payload as wire.Decoded[];
      const handler = this._documentsDetached.get(ident);
      if (handler !== undefined) this._dispatch(handler as Handler, Number(tail[0]), tail.slice(2).map(Number));
      return;
    }
    if (kind === wire.OCC_BACK_REQUESTED) {
      const handler = this._backRequested.get(ident);
      if (handler !== undefined) this._dispatch(handler);
      return;
    }
    if (kind === wire.OCC_SHEET_DISMISSED) {
      // One-shot: the sheet is gone; both registrations retire with it.
      this._dismissRequested.delete(ident);
      const handler = this._sheetDismissed.get(ident);
      this._sheetDismissed.delete(ident);
      if (handler !== undefined) this._dispatch(handler);
      return;
    }
    if (kind === wire.OCC_DISMISS_REQUESTED) {
      const handler = this._dismissRequested.get(ident);
      if (handler !== undefined) this._dispatch(handler);
      return;
    }
    if (kind === wire.OCC_ALERT_RESULT) {
      const handler = this._alertHandlers.get(ident);
      this._alertHandlers.delete(ident);
      const choice = alertChoice(payload as number);
      if (handler !== undefined) this._dispatch(handler as Handler, choice);
      return;
    }
    if (kind === wire.OCC_TOAST_RESULT) {
      const handler = this._toastHandlers.get(ident);
      this._toastHandlers.delete(ident);
      const outcome = toastOutcome(payload as number);
      if (handler !== undefined) this._dispatch(handler as Handler, outcome);
      return;
    }
    if (kind === wire.OCC_LINK_OPENED) {
      // ident is the ROUTE the core matched (docs/app-links-plan.md
      // §4), and NOT one-shot. TWO DROPS WITH DISJOINT CAUSES: route 0
      // is a URL NO ROUTE TOOK, which the core announced naming every
      // declared pattern, so it is silent here — two lines for one
      // event teaches a reader to distrust both, and this slice has no
      // registrar for a miss; a route that matched and reached no
      // handler is this binding's to announce, naming its registrar.
      // The payload is ONE FLAT RUN of Str values: the url, then the
      // params in name/value pairs (wire.ts's arm).
      const flat = payload as string[];
      const url = flat[0] ?? "";
      const handler = this._linkHandlers.get(ident);
      if (handler !== undefined) {
        const params: Record<string, string> = {};
        for (let i = 1; i + 1 < flat.length; i += 2) params[flat[i]!] = flat[i + 1]!;
        this._dispatch(handler as Handler, params);
      } else if (ident !== 0) {
        process.stderr.write(
          `kaya: link ${url} matched route ${ident} and reached no handler — none is registered for it (kaya.link)\n`,
        );
      }
      return;
    }
    if (kind === wire.OCC_NOTIFICATION_RESULT || kind === wire.OCC_NOTIFICATION_REPLIED) {
      // THE ORDER IS THE SEMANTICS (docs/tasks-s9-plan.md R1), and
      // tools/check-sugar-surface.py reads it out of this arm: the
      // one-shot handler bound at the show first, retiring with the
      // result; else the process-level one, which does not; else the
      // drop is announced.
      const handler = this._notificationHandlers.get(ident);
      this._notificationHandlers.delete(ident);
      const outcome: NotificationOutcome =
        kind === wire.OCC_NOTIFICATION_RESULT ? notificationOutcome(payload as number) : { replied: String(payload) };
      if (handler !== undefined) {
        this._dispatch(handler as Handler, outcome);
        return;
      }
      const act = this._notificationActivation;
      if (act !== undefined) {
        this._dispatch(act as Handler, ident, outcome);
        return;
      }
      const word = typeof outcome === "string" ? outcome : "replied";
      process.stderr.write(
        `kaya: notification ${ident} outcome ${word} reached no handler — none was bound at the show and no process-level handler is registered (kaya.onNotificationActivation)\n`,
      );
      return;
    }
    if (kind === wire.OCC_BACKUP_LEFT) {
      const [file, document, name, measured] = payload as [number, number, string, string];
      const left = new LeftoverBackup(
        Number(ident),
        String(name),
        new PickedFile(Number(file), String(name), ""),
        Number(document) === 0 ? null : new PickedFile(Number(document), String(name), ""),
        String(measured),
      );
      if (this._backupLeft !== undefined) {
        this._dispatch(this._backupLeft as Handler, left);
      } else {
        process.stderr.write(
          `kaya: a save of ${name} did not finish and left a backup, and no handler is registered (kaya.onBackupLeft); it stays for the next launch\n`,
        );
      }
      return;
    }
    if (kind === wire.OCC_FILE_DIALOG_RESULT) {
      const handler = this._fileDialogHandlers.get(ident);
      this._fileDialogHandlers.delete(ident);
      if (handler !== undefined) {
        const files = (payload as wire.PickedTriple[]).map(([h, n, p]) => new PickedFile(h, n, p));
        this._dispatch(handler as Handler, files);
      }
      return;
    }
    if (kind === wire.OCC_CLIPBOARD_RESULT) {
      const handler = this._clipboardHandlers.get(ident);
      this._clipboardHandlers.delete(ident);
      if (handler !== undefined) this._dispatch(handler as Handler, representation(payload as wire.ClipPayload));
      return;
    }
    if (kind === wire.OCC_UNDONE || kind === wire.OCC_REDONE) {
      const undoPayload = payload as wire.UndoPayload;
      const text = undoPayload.label;
      const delta = undoDelta(this, undoPayload);
      this._absorbUndo(delta);
      const handler = (kind === wire.OCC_UNDONE ? this._undone : this._redone).get(ident);
      if (handler !== undefined) this._dispatch(handler as Handler, text, delta);
      return;
    }
    if (kind === wire.OCC_DRAW_REQUESTED || kind === wire.OCC_TICK) {
      this._answerCanvas(ident, kind, payload as wire.Decoded[]);
      return;
    }
    if (kind === wire.OCC_TEXT_EDITED || kind === wire.OCC_TEXT_FORMATTED) {
      // THE DOCUMENT FOLLOWS FIRST AND WITHOUT A HANDLER, as an undo's
      // mirrors do (docs/rich-text-plan.md R1): an app that registered
      // neither delta still reads a current document(). A STAMPED copy's
      // act folds into its ROW's Document field instead, by the same
      // rule (§19).
      const flat = payload as wire.Decoded[];
      let arg: Edit | Format;
      if (kind === wire.OCC_TEXT_EDITED) {
        const runs = runsFrom(flat.slice(4));
        arg = new Edit(decodedSpan("text_edited", flat[1], flat[2]), flat[3] as string, runs);
        arg.source = editSource(flat[0] as number);
        const edit = arg;
        if (keys.length === 0) this._absorbEdit(ident, edit.range, edit.inserted, runs);
        else this._foldRowDocument(ident, keys as Key[], (doc) => foldEdit(doc, edit.range, edit.inserted, runs));
      } else {
        const [removed, start, stop, name, value] = flat as [number, number, number, string, string];
        const span = decodedSpan("text_formatted", start, stop);
        const held = removed !== 0 ? null : value;
        arg = { range: span, name, value: held, isFlag: held === FLAG };
        if (keys.length === 0) this._absorbFormat(ident, span, name, held);
        else this._foldRowDocument(ident, keys as Key[], (doc) => foldFormat(doc, span, name, held));
      }
      const handler = keys.length > 0 ? this._nodeHandlers.get(menuKey(kind, ident)) : this._widgetHandlers.get(menuKey(kind, ident));
      if (handler !== undefined) this._dispatch(handler, ...this._rowArgs(ident, keys as Key[]), arg);
      return;
    }
    if (kind === wire.OCC_PLAYER_CHANGED || kind === wire.OCC_PLAYER_POSITION || kind === wire.OCC_SEEK_COMPLETED || kind === wire.OCC_PLAYER_TRACKS || kind === wire.OCC_CAPTION_CUE) {
      // THE MIRROR FOLLOWS FIRST, handler or none. The surface-pair decode
      // hands position/seek back as (position, player).
      const pair = kind === wire.OCC_PLAYER_POSITION || kind === wire.OCC_SEEK_COMPLETED;
      const seat = this._players.get(Number(pair ? payload : ident));
      if (seat === undefined || seat._stale(kind, pair ? ident : payload)) return;
      seat._absorb(kind, pair ? ident : payload);
      for (const [fn, args] of seat._handlers(kind)) this._dispatch(fn, ...args);
      return;
    }
    if (kind === wire.OCC_CAPTURE_CHANGED || kind === wire.OCC_CAPTURE_OVERRUN) {
      // The surface-pair decode hands an overrun back as (behind, capture).
      const pair = kind === wire.OCC_CAPTURE_OVERRUN;
      const seat = this._captures.get(Number(pair ? payload : ident));
      if (seat === undefined) return;
      seat._absorb(kind, payload);
      for (const [fn, args] of seat._handlers(kind, pair ? ident : payload)) this._dispatch(fn, ...args);
      return;
    }
    if (kind === wire.OCC_VOICE_CHANGED) {
      const seat = this._voices.get(Number(ident));
      if (seat === undefined) return;
      const [route, detail] = payload as [number, string];
      seat._route = known(VOICE_ROUTES, Number(route), "voice route");
      seat._detail = String(detail);
      if (seat._onRoute !== undefined) this._dispatch(seat._onRoute as Handler, seat._route, seat._detail);
      return;
    }
    if (kind === wire.OCC_CAPTURE_PERMISSION) {
      const [k, p] = payload as [number, number];
      const which = known(CAPTURE_KINDS, Number(k), "capture kind");
      const granted = known(PERMISSIONS, Number(p), "permission");
      this._capturePermissions.set(which, granted);
      if (this._onPermission !== undefined) this._dispatch(this._onPermission as Handler, which, granted);
      return;
    }
    if (kind === wire.OCC_FONT_FACES) {
      const tail = payload as wire.Decoded[];
      const flat = tail.slice(2);
      const faces: FontFace[] = [];
      for (let i = 0; i + 3 < flat.length; i += 4) {
        faces.push({ weight: Number(flat[i]), italic: Boolean(flat[i + 1]), width: Number(flat[i + 2]), name: String(flat[i + 3]) });
      }
      if (this._onFontFaces !== undefined) this._dispatch(this._onFontFaces as Handler, String(tail[0]), faces);
      return;
    }
    if (kind === wire.OCC_FONT_DIALOG_RESULT) {
      // One-shot; CANCEL IS AN EMPTY FAMILY, delivered as null.
      const [weight, italic, width, family] = payload as wire.Decoded[];
      const handler = this._fontDialogHandlers.get(ident);
      this._fontDialogHandlers.delete(ident);
      const choice: FontChoice | null = String(family) === "" ? null
        : { family: String(family), weight: Number(weight), italic: Number(italic) !== 0, width: Number(width) };
      if (handler !== undefined) this._dispatch(handler as Handler, choice);
      return;
    }
    if (kind === wire.OCC_FONT_FAMILIES) {
      const families = (payload as wire.Decoded[]).slice(1).map(String);
      if (this._onFontFamilies !== undefined) this._dispatch(this._onFontFamilies as Handler, families);
      return;
    }
    if (kind === wire.OCC_CAPTURE_DEVICES) {
      const flat = (payload as wire.Decoded[]).slice(1);
      const devices: CaptureDevice[] = [];
      for (let i = 0; i + 4 < flat.length; i += 5) {
        devices.push({
          id: String(flat[i]),
          name: String(flat[i + 1]),
          kind: known(CAPTURE_KINDS, Number(flat[i + 2]), "capture kind"),
          facing: known(CAMERA_FACINGS, Number(flat[i + 3]), "camera facing"),
          preferred: Boolean(flat[i + 4]),
        });
      }
      this._captureDevices = devices;
      if (this._onCaptureDevices !== undefined) this._dispatch(this._onCaptureDevices as Handler, devices);
      return;
    }
    if (kind === wire.OCC_READER_FRAME || kind === wire.OCC_READER_PROGRESS || kind === wire.OCC_READER_PEAKS || kind === wire.OCC_READER_DONE || kind === wire.OCC_IMAGE_LOADED) {
      for (const [fn, args] of this._readerAnswer(kind, ident, payload as wire.Decoded[])) this._dispatch(fn, ...args);
      return;
    }
    if (kind === wire.OCC_SESSION_ACTION) {
      const act = this._sessionAction;
      if (act !== undefined) {
        const [action, atMs] = payload as [number, number];
        this._dispatch(act as Handler, sessionAction(Number(action)), Number(atMs));
      }
      return;
    }
    if (kind === wire.OCC_MENU_ACTIVATED || kind === wire.OCC_MENU_TOGGLED || kind === wire.OCC_MENU_VALUE_CHANGED) {
      const handler = this._menuHandlers.get(menuKey(kind, ident));
      if (handler === undefined) return;
      const args: unknown[] = this._rowArgs(ident, keys as Key[], true);
      if (kind === wire.OCC_MENU_TOGGLED) args.push(payload);
      else if (kind === wire.OCC_MENU_VALUE_CHANGED) args.push(Math.trunc(payload as number));
      this._dispatch(handler, ...args);
      return;
    }
    const handler = keys.length > 0 ? this._nodeHandlers.get(menuKey(kind, ident)) : this._widgetHandlers.get(menuKey(kind, ident));
    if (handler === undefined) return;
    const args: unknown[] = this._rowArgs(ident, keys as Key[]);
    if (kind === wire.OCC_PASTED) args.push(representation(payload as wire.ClipPayload));
    // A drop rides the same tag with four more words (docs/dnd-plan.md D1);
    // a null operation is a cancelled or refused drag, not an error.
    else if (kind === wire.OCC_DROPPED) args.push(dropped(payload as wire.DroppedPayload));
    else if (kind === wire.OCC_DRAG_ENDED) args.push(operation(payload as number));
    else if (kind === wire.OCC_RANGE_CHANGED || kind === wire.OCC_RANGE_COMMITTED) args.push(...(payload as unknown[]).map(Number));
    else if (kind === wire.OCC_TEXT_SELECTED) args.push(selectionOf(payload as wire.Decoded[]));
    else if (payload !== null) args.push(payload);
    this._dispatch(handler, ...args);
  }

  /** Start dispatching occurrences on this thread — the worker that IS
   * the app thread. Returns a promise that settles when the core shuts
   * down; the exit code is the main thread's, which ends the process. */
  run(): Promise<void> {
    // The scene is queued by now; the main thread may enter the loop.
    runtime.signalReady();
    return new Promise((resolve) => {
      this._shutdown = resolve;
      runtime.startPump((occ) => {
        if (occ === null) {
          const done = this._shutdown;
          this._shutdown = null;
          if (done !== null) done();
          return;
        }
        this._onOccurrence(occ);
      });
    });
  }
}
