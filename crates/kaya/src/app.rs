//! The app thread's view of the world: occurrences in, transactions out.
//!
//! The collection IS the model, the only copy: every mutation op edits it
//! and queues the wire delta in the same call, and a transaction dropped
//! without commit abandons both. A [`Collection`] handle names one instance
//! — the root handle is the live-zone table, `at(key)` selects the instance
//! inside a stamped copy, one key per enclosing For.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

mod tasks;
mod media;
mod capture;
mod farend;
mod images;
pub use images::RowImages;
pub use capture::{CaptureReading, CaptureRef};
pub use farend::{SurfaceFrames, VoiceWriter};
pub use media::{can_play, Frame, MediaSource, PlayerReading, PlayerRef, ReadError, SessionRef};
pub use tasks::{
    AlertFutureRef, ClipboardFutureRef, DialogFuture, FileFutureRef, FontFutureRef, SaveFutureRef, TaskOutcome, TaskScope,
};

use crate::protocol::{
    Inbox,
    AlertChoice, AlertId, AlertSpec,
    CollectionId, CommandKind, DEFAULT_WINDOW, Detent, EntryProp, MenuItemId, MenuItemKind, MenuProp,
    Occurrence, Path, Prop, PropValue,
    Record, SectionProp, SheetProp, SignalId, TypefaceRequest, WindowId, WindowProp,
    DocumentProp, RegionEdge,
    TemplateNodeId, TextRange, Transaction, TxOp, Value, ValueType, WidgetId, WidgetKind,
};

// The guest's struct declaration is the schema: the derive writes the wire
// schema, the conversions and one typed field token per field, so schema,
// insert order and indexes cannot drift.

/// A value-kind marker, unifying field tokens with prop tokens at
/// compile time.
pub trait ValueKind {
    const TYPE: ValueType;
}
pub struct StrKind;
pub struct BoolKind;
pub struct I64Kind;
pub struct F64Kind;
/// The blob marker, so a record field of encoded bytes can address a
/// template image the way a Str field addresses a label.
pub struct BlobKind;
impl ValueKind for StrKind {
    const TYPE: ValueType = ValueType::Str;
}
impl ValueKind for BoolKind {
    const TYPE: ValueType = ValueType::Bool;
}
impl ValueKind for I64Kind {
    const TYPE: ValueType = ValueType::I64;
}
impl ValueKind for F64Kind {
    const TYPE: ValueType = ValueType::F64;
}
impl ValueKind for BlobKind {
    const TYPE: ValueType = ValueType::Blob;
}
/// The picker markers (docs/datetime-plan.md D2): a civil date or time,
/// an I64 on the wire in packed decimal, a `Date`/`Time` in the app.
pub struct DateKind;
pub struct TimeKind;
impl ValueKind for DateKind {
    const TYPE: ValueType = ValueType::I64;
}
impl ValueKind for TimeKind {
    const TYPE: ValueType = ValueType::I64;
}
/// docs/color-picker-plan.md §2: an sRGB colour, a packed I64 on the wire.
pub struct ColorKind;
impl ValueKind for ColorKind {
    const TYPE: ValueType = ValueType::I64;
}
/// docs/styling-pass-plan.md Y7: a label's tint, an I64 on the wire.
pub struct TintKind;
impl ValueKind for TintKind {
    const TYPE: ValueType = ValueType::I64;
}
/// docs/media-player-plan.md M16 (21): a stamped button's symbol, an I64 on the wire.
pub struct SymbolKind;
impl ValueKind for SymbolKind {
    const TYPE: ValueType = ValueType::I64;
}
/// docs/network-images-plan.md N2: an image's phase, an I64 on the wire.
pub struct ImagePhaseKind;
impl ValueKind for ImagePhaseKind {
    const TYPE: ValueType = ValueType::I64;
}
/// docs/media-plan.md §7b: a player, its id as an I64 on the wire, 0 none.
pub struct PlayerKind;
impl ValueKind for PlayerKind {
    const TYPE: ValueType = ValueType::I64;
}

/// A first-class typed projection: one field of a record type, by
/// position, for the two sites with no record instance in hand — binding a
/// field in template position, and updating one field of one entry.
pub struct Field<K> {
    pub index: u32,
    _kind: PhantomData<K>,
}

// Written by hand because `#[derive(Copy)]` would demand `K: Copy` of the
// marker types. NOT A NICETY: without it, binding one row field to two
// widgets in the same template fails to compile with a moved-value error.
impl<K> Clone for Field<K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K> Copy for Field<K> {}

/// One of the addressable sources a template property binds to: a
/// constant, a signal, or a field of the enclosing For's element. The kind
/// parameter keeps constants and fields honest at compile time; signals
/// stay runtime-checked.
pub struct TplSource<K> {
    inner: SourceInner,
    _kind: PhantomData<K>,
}

enum SourceInner {
    Const(Value),
    Signal(SignalId),
    Field(u32),
}

impl From<&str> for TplSource<StrKind> {
    fn from(s: &str) -> Self {
        TplSource { inner: SourceInner::Const(Value::Str(s.to_owned())), _kind: PhantomData }
    }
}

impl From<bool> for TplSource<BoolKind> {
    fn from(b: bool) -> Self {
        TplSource { inner: SourceInner::Const(Value::Bool(b)), _kind: PhantomData }
    }
}

/// The numeric constants, so a template's slider, progress bar or
/// choice index can be a literal where it does not vary per row —
/// `t.progress(0.5)` beside `t.progress(row.pct)`.
impl From<f64> for TplSource<F64Kind> {
    fn from(n: f64) -> Self {
        TplSource { inner: SourceInner::Const(Value::F64(n)), _kind: PhantomData }
    }
}

impl From<i64> for TplSource<I64Kind> {
    fn from(n: i64) -> Self {
        TplSource { inner: SourceInner::Const(Value::I64(n)), _kind: PhantomData }
    }
}

/// A picker's constant value in a template — `t.date_picker(due)` beside
/// `t.date_picker(Item::due())`.
impl From<crate::Date> for TplSource<DateKind> {
    fn from(d: crate::Date) -> Self {
        TplSource { inner: SourceInner::Const(Value::from(d)), _kind: PhantomData }
    }
}

impl From<crate::Time> for TplSource<TimeKind> {
    fn from(t: crate::Time) -> Self {
        TplSource { inner: SourceInner::Const(Value::from(t)), _kind: PhantomData }
    }
}

impl From<crate::Color> for TplSource<ColorKind> {
    fn from(c: crate::Color) -> Self {
        TplSource { inner: SourceInner::Const(Value::from(c)), _kind: PhantomData }
    }
}

/// Encoded image bytes as a constant source. The owning conversions
/// only — `&[u8]` would need a lifetime the source outlives, and the
/// blob channel wants an Arc anyway.
impl<T: Into<crate::protocol::Blob>> From<T> for TplSource<BlobKind> {
    fn from(bytes: T) -> Self {
        TplSource { inner: SourceInner::Const(Value::Blob(bytes.into())), _kind: PhantomData }
    }
}

/// Every stamped copy showing one player is refused by the one-view rule
/// (docs/media-plan.md §7b); a row's own player field is the usual source.
impl From<crate::protocol::PlayerId> for TplSource<PlayerKind> {
    fn from(p: crate::protocol::PlayerId) -> Self {
        TplSource { inner: SourceInner::Const(Value::from(p)), _kind: PhantomData }
    }
}

impl From<Symbol> for TplSource<SymbolKind> {
    fn from(s: Symbol) -> Self {
        TplSource { inner: SourceInner::Const(Value::I64(s as i64)), _kind: PhantomData }
    }
}

impl From<Tint> for TplSource<TintKind> {
    fn from(t: Tint) -> Self {
        TplSource { inner: SourceInner::Const(Value::I64(t.wire())), _kind: PhantomData }
    }
}

impl From<Tint> for LiveSource<TintKind> {
    fn from(t: Tint) -> Self {
        LiveSource { inner: LiveInner::Const(Value::I64(t.wire())), _kind: PhantomData }
    }
}

impl From<crate::Color> for LiveSource<ColorKind> {
    fn from(c: crate::Color) -> Self {
        LiveSource { inner: LiveInner::Const(Value::from(c)), _kind: PhantomData }
    }
}

impl From<crate::protocol::ImagePhase> for TplSource<ImagePhaseKind> {
    fn from(p: crate::protocol::ImagePhase) -> Self {
        TplSource { inner: SourceInner::Const(Value::from(p)), _kind: PhantomData }
    }
}

impl<K> From<SignalId> for TplSource<K> {
    fn from(s: SignalId) -> Self {
        TplSource { inner: SourceInner::Signal(s), _kind: PhantomData }
    }
}

impl<K> From<Field<K>> for TplSource<K> {
    fn from(f: Field<K>) -> Self {
        TplSource { inner: SourceInner::Field(f.index), _kind: PhantomData }
    }
}

/// What a LIVE widget's Str prop can take: a constant or a signal — the
/// template zone's [`TplSource`] without its element arm, since a row
/// field means nothing outside a template and the root refuses one.
pub struct LiveSource<K> {
    inner: LiveInner,
    _kind: PhantomData<K>,
}

enum LiveInner {
    Const(Value),
    Signal(SignalId),
}

impl From<&str> for LiveSource<StrKind> {
    fn from(s: &str) -> Self {
        LiveSource { inner: LiveInner::Const(Value::Str(s.to_owned())), _kind: PhantomData }
    }
}

impl From<String> for LiveSource<StrKind> {
    fn from(s: String) -> Self {
        LiveSource { inner: LiveInner::Const(Value::Str(s)), _kind: PhantomData }
    }
}

impl From<crate::protocol::ImagePhase> for LiveSource<ImagePhaseKind> {
    fn from(p: crate::protocol::ImagePhase) -> Self {
        LiveSource { inner: LiveInner::Const(Value::from(p)), _kind: PhantomData }
    }
}

impl<T: Into<crate::protocol::Blob>> From<T> for LiveSource<BlobKind> {
    fn from(bytes: T) -> Self {
        LiveSource { inner: LiveInner::Const(Value::Blob(bytes.into())), _kind: PhantomData }
    }
}

impl<K> From<SignalId> for LiveSource<K> {
    fn from(s: SignalId) -> Self {
        LiveSource { inner: LiveInner::Signal(s), _kind: PhantomData }
    }
}

impl From<f64> for LiveSource<F64Kind> {
    fn from(v: f64) -> Self {
        LiveSource { inner: LiveInner::Const(Value::F64(v)), _kind: PhantomData }
    }
}

impl From<bool> for LiveSource<BoolKind> {
    fn from(v: bool) -> Self {
        LiveSource { inner: LiveInner::Const(Value::Bool(v)), _kind: PhantomData }
    }
}

impl From<u32> for LiveSource<F64Kind> {
    fn from(v: u32) -> Self {
        LiveSource { inner: LiveInner::Const(Value::F64(f64::from(v))), _kind: PhantomData }
    }
}

impl<K> Field<K> {
    pub const fn new(index: u32) -> Self {
        Field {
            index,
            _kind: PhantomData,
        }
    }
}

impl Field<StrKind> {
    /// The whole element of a scalar collection, as a source.
    pub const fn element() -> Self {
        Field::new(0)
    }
}

/// A property with its value kind in the type, so bind_field can unify the
/// prop's kind with the field's at compile time. Prop stays the wire form.
pub struct PropToken<K> {
    pub prop: Prop,
    _kind: PhantomData<K>,
}

pub mod props {
    use super::{BoolKind, PropToken, StrKind};
    use crate::protocol::Prop;
    use std::marker::PhantomData;

    pub const TEXT: PropToken<StrKind> = PropToken {
        prop: Prop::Text,
        _kind: PhantomData,
    };
    pub const CHECKED: PropToken<BoolKind> = PropToken {
        prop: Prop::Checked,
        _kind: PhantomData,
    };
}

/// A Rust type that can be one record field.
pub trait KayaField: Clone {
    type Kind: ValueKind;
    fn to_value(&self) -> Value;
    fn from_value(v: &Value) -> Self;
}

impl KayaField for String {
    type Kind = StrKind;
    fn to_value(&self) -> Value {
        Value::Str(self.clone())
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::Str(s) => s.clone(),
            other => panic!("kaya: expected a Str field, model holds {other:?}"),
        }
    }
}

/// A stamped copy's document is a record field (docs/rich-text-plan.md §19).
impl KayaField for Document {
    type Kind = BlobKind;
    fn to_value(&self) -> Value {
        Value::Blob(crate::protocol::Blob::from(self))
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::Blob(b) => Document::from_blob(b),
            other => panic!("kaya: expected a Document (Blob) field, model holds {other:?}"),
        }
    }
}

impl From<&Document> for crate::protocol::Blob {
    fn from(d: &Document) -> Self {
        crate::protocol::Blob(crate::wire::document_blob(&d.extra, &d.text, &d.runs))
    }
}

impl From<Document> for crate::protocol::Blob {
    fn from(d: Document) -> Self {
        (&d).into()
    }
}

impl Document {
    pub(crate) fn from_blob(b: &crate::protocol::Blob) -> Document {
        let (extra, text, runs) = crate::wire::read_document_blob(&b.0);
        Document { text, runs, extra }
    }
}

/// A row's encoded bytes, an image's source (docs/network-images-plan.md N16).
impl KayaField for Vec<u8> {
    type Kind = BlobKind;
    fn to_value(&self) -> Value {
        Value::Blob(crate::protocol::Blob::from(self.as_slice()))
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::Blob(b) => b.0.to_vec(),
            other => panic!("kaya: expected a bytes (Blob) field, model holds {other:?}"),
        }
    }
}

impl KayaField for crate::protocol::ImagePhase {
    type Kind = ImagePhaseKind;
    fn to_value(&self) -> Value {
        Value::from(*self)
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::I64(raw) => crate::protocol::ImagePhase::from_wire(*raw)
                .unwrap_or_else(|| panic!("kaya: {raw} is no image phase (shown 0, loading 1, failed 2)")),
            other => panic!("kaya: expected an image phase (an I64 on the wire), model holds {other:?}"),
        }
    }
}

impl KayaField for bool {
    type Kind = BoolKind;
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::Bool(b) => *b,
            other => panic!("kaya: expected a Bool field, model holds {other:?}"),
        }
    }
}

impl KayaField for i64 {
    type Kind = I64Kind;
    fn to_value(&self) -> Value {
        Value::I64(*self)
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::I64(n) => *n,
            other => panic!("kaya: expected an I64 field, model holds {other:?}"),
        }
    }
}

impl KayaField for f64 {
    type Kind = F64Kind;
    fn to_value(&self) -> Value {
        Value::F64(*self)
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::F64(x) => *x,
            other => panic!("kaya: expected an F64 field, model holds {other:?}"),
        }
    }
}

/// A record field that IS a date (docs/datetime-plan.md D10, wide): an
/// I64 on the wire, a `Date` everywhere the record is touched, and the
/// field a template picker binds through `Item::due()`.
impl KayaField for crate::Date {
    type Kind = DateKind;
    fn to_value(&self) -> Value {
        Value::from(*self)
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::I64(n) => crate::Date::from_packed(*n)
                .unwrap_or_else(|why| panic!("kaya: a Date field holds {n}, which is not one: {why}")),
            other => panic!("kaya: expected a Date field (I64 on the wire), model holds {other:?}"),
        }
    }
}

impl KayaField for crate::Time {
    type Kind = TimeKind;
    fn to_value(&self) -> Value {
        Value::from(*self)
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::I64(n) => crate::Time::from_packed(*n)
                .unwrap_or_else(|why| panic!("kaya: a Time field holds {n}, which is not one: {why}")),
            other => panic!("kaya: expected a Time field (I64 on the wire), model holds {other:?}"),
        }
    }
}

impl KayaField for crate::Color {
    type Kind = ColorKind;
    fn to_value(&self) -> Value {
        Value::from(*self)
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::I64(n) => crate::Color::from_packed(*n)
                .unwrap_or_else(|why| panic!("kaya: a Color field holds {n}, which is not one: {why}")),
            other => panic!("kaya: expected a Color field (I64 on the wire), model holds {other:?}"),
        }
    }
}

/// A row's symbol (docs/media-player-plan.md M16 (21)): the playing row's pause.
impl KayaField for Symbol {
    type Kind = SymbolKind;
    fn to_value(&self) -> Value {
        Value::I64(*self as i64)
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::I64(n) => Symbol::from_wire(*n).unwrap_or_else(|| panic!("kaya: {n} is no symbol")),
            other => panic!("kaya: expected a symbol (an I64 on the wire), model holds {other:?}"),
        }
    }
}

/// A row's tint (docs/styling-pass-plan.md Y7): the playing track's title.
impl KayaField for Tint {
    type Kind = TintKind;
    fn to_value(&self) -> Value {
        Value::I64(self.wire())
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::I64(n) => Tint::from_wire(*n).unwrap_or_else(|| panic!("kaya: {n} is no tint")),
            other => panic!("kaya: expected a tint (an I64 on the wire), model holds {other:?}"),
        }
    }
}

/// A row's player (docs/media-plan.md §7b): the field a stamped video view
/// shows. `Option<PlayerId>` spells a row showing none.
impl KayaField for crate::protocol::PlayerId {
    type Kind = PlayerKind;
    fn to_value(&self) -> Value {
        Value::I64(self.0 as i64)
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::I64(n) if *n > 0 => crate::protocol::PlayerId(*n as u64),
            other => panic!("kaya: expected a player field (a nonzero I64 on the wire), model holds {other:?}"),
        }
    }
}

impl KayaField for Option<crate::protocol::PlayerId> {
    type Kind = PlayerKind;
    fn to_value(&self) -> Value {
        Value::I64(self.map_or(0, |p| p.0 as i64))
    }
    fn from_value(v: &Value) -> Self {
        match v {
            Value::I64(0) => None,
            Value::I64(n) if *n > 0 => Some(crate::protocol::PlayerId(*n as u64)),
            other => panic!("kaya: expected a player field (an I64 on the wire), model holds {other:?}"),
        }
    }
}

/// Type-directed key extraction from a row's path — `KayaField`'s own
/// conversion applied to `Path` itself: `path.key::<String>(0)`.
pub trait PathKey {
    fn key<K: KayaField>(&self, level: usize) -> K;

    fn try_key<K: KayaField>(&self, level: usize) -> Option<K>;
}

impl PathKey for Path {
    fn key<K: KayaField>(&self, level: usize) -> K {
        self.try_key(level).unwrap_or_else(|| {
            panic!("kaya: this path has {} level(s) and level {level} was asked for", self.len())
        })
    }

    fn try_key<K: KayaField>(&self, level: usize) -> Option<K> {
        self.get(level).map(K::from_value)
    }
}

/// A collection element type: one field-type list per constructor, with
/// the conversions, derived by `#[derive(KayaGen)]` from the type's shape.
pub trait KayaSum: Clone {
    /// One schema per constructor, indexed by discriminant.
    const VARIANTS: &'static [&'static [ValueType]];
    /// The discriminant this value holds — what an insert or update
    /// witnesses onto the wire.
    fn variant(&self) -> u32;
    fn to_values(&self) -> Record;
    fn from_parts(variant: u32, values: &[Value]) -> Self;
}

/// The one-constructor refinement: a record type, whose fields have stable
/// indexes. Sums reach the same wire through their per-variant handles.
pub trait KayaRecord: KayaSum {
    const SCHEMA: &'static [ValueType];
    fn from_values(values: &[Value]) -> Self {
        Self::from_parts(0, values)
    }
}

/// The template eliminator for a sum `T`: a record of arms, one per
/// constructor, generated by the derive. The struct literal is the totality
/// check, and each arm's handles ride out in the matching field of `Out`;
/// an arm spelled `|_| {}` renders that constructor as nothing.
pub trait KayaCases<T: KayaSum> {
    type Out;
    #[doc(hidden)]
    fn declare(self, t: &mut Tpl<'_, '_>) -> Self::Out;
}

/// A scalar collection is the one-variant one-field case: a String
/// element, constructor 0, field 0.
impl KayaSum for String {
    const VARIANTS: &'static [&'static [ValueType]] = &[&[ValueType::Str]];
    fn variant(&self) -> u32 {
        0
    }
    fn to_values(&self) -> Record {
        vec![Value::Str(self.clone())]
    }
    fn from_parts(_variant: u32, values: &[Value]) -> Self {
        <String as KayaField>::from_value(&values[0])
    }
}

impl KayaRecord for String {
    const SCHEMA: &'static [ValueType] = &[ValueType::Str];
}

/// A record type with a generated patch builder — one typed setter per
/// field, each lowering to update_field — and its guarded twin, whose
/// setters gather one collection_patch_if.
pub trait KayaPatch: KayaRecord {
    /// The generated builder, holding the transaction borrow.
    type Builder<'t, 'c>
    where
        'c: 't;
    type GuardedBuilder<'t, 'c>
    where
        'c: 't;
    #[doc(hidden)]
    fn patch_if_builder<'t, 'c>(
        tx: &'t mut Tx<'c>,
        instance: &Collection<Self>,
        key: Value,
        guard_field: u32,
        guard: Value,
    ) -> Self::GuardedBuilder<'t, 'c>;
    #[doc(hidden)]
    fn patch_builder<'t, 'c>(
        tx: &'t mut Tx<'c>,
        instance: &Collection<Self>,
        key: Value,
    ) -> Self::Builder<'t, 'c>;
}

impl<T: KayaPatch> Collection<T> {
    /// Typed field writes with the key spelled once:
    /// `todos.patch(tx, key).done(true).title("x")`.
    pub fn patch<'t, 'c>(&self, tx: &'t mut Tx<'c>, key: impl Into<Value>) -> T::Builder<'t, 'c> {
        T::patch_builder(tx, self, key.into())
    }

    /// The same writes, made only while row `key` exists and its `field`
    /// still holds `expected`; otherwise nothing, and no panic
    /// (docs/network-images-plan.md N7). The chain is one record, sent
    /// when the statement ends: `tracks.patch_if(tx, key, Track::art_url(),
    /// url).art(bytes).phase(ImagePhase::Shown);`.
    pub fn patch_if<'t, 'c, K: ValueKind, V: KayaField<Kind = K>>(
        &self,
        tx: &'t mut Tx<'c>,
        key: impl Into<Value>,
        field: Field<K>,
        expected: V,
    ) -> T::GuardedBuilder<'t, 'c> {
        T::patch_if_builder(tx, self, key.into(), field.index, expected.to_value())
    }
}

/// One instance of a collection: the table inside the stamped copy selected
/// by `path` (empty for a live-zone collection). Entries keep insertion
/// order, matching the core's rendering.
#[derive(Clone, Debug)]
struct Instance {
    path: Vec<Value>,
    /// (key, variant, fields): the discriminant rides with the record,
    /// so first/last queries and refined accessors read the same fold
    /// the core holds.
    entries: Vec<(Value, u32, Record)>,
}

/// A collection instance handle, typed by its element: the collection plus
/// the key path selecting one stamped copy's table.
/// `tx.collection::<T>()` returns the root handle; `at(key)` steps into a
/// copy, one key per enclosing For.
#[derive(Debug)]
pub struct Collection<T: KayaSum = String> {
    id: CollectionId,
    path: Vec<Value>,
    _element: PhantomData<T>,
}

// Derived Clone would require T: Clone on the handle itself; the handle
// clones regardless of the element.
impl<T: KayaSum> Clone for Collection<T> {
    fn clone(&self) -> Self {
        Collection {
            id: self.id,
            path: self.path.clone(),
            _element: PhantomData,
        }
    }
}

impl<T: KayaSum> Collection<T> {
    /// The for-statement form: `for mut row in todos.rows(&mut tx)` traces
    /// the record template — the body runs once, and the row's Drop closes
    /// the template (break- and panic-safe). The argument is the zone the
    /// For is declared in ([`ForScope`]).
    pub fn rows<'t, 'b, S: ForScope<'b>>(
        &self,
        scope: &'t mut S,
    ) -> Rows<'t, 'b, S::RowsId> {
        assert_root(self);
        let tx = scope.zone_tx();
        // Allocated HERE rather than at first iteration, so the builder
        // chain (columns / on_sort) has the handle (docs/tables-plan.md).
        let for_id = <S::RowsId as for_scope::Id>::alloc(tx);
        Rows {
            tx: Some(tx),
            collection: self.id,
            for_id,
            columns: None,
        }
    }

    /// A signal the binding recomputes from this collection's entries
    /// after every mutation, written into the same transaction. The
    /// closure is pure presentation; the core sees an ordinary signal.
    pub fn derive<V: Into<Value>>(
        &self,
        tx: &mut Tx<'_>,
        compute: impl Fn(&[(Value, T)]) -> V + Send + Sync + 'static,
    ) -> SignalId {
        assert_root(self);
        let compute = std::sync::Arc::new(move |entries: &[(Value, u32, Record)]| {
            let typed: Vec<(Value, T)> = entries
                .iter()
                .map(|(k, variant, record)| (k.clone(), T::from_parts(*variant, record)))
                .collect();
            compute(&typed).into()
        });
        // The entries already present: a derive declared mid-transaction
        // still starts consistent.
        let entries: Vec<(Value, u32, Record)> = tx
            .ctx
            .model
            .borrow()
            .get(&self.id)
            .and_then(|instances| instances.iter().find(|i| i.path.is_empty()))
            .map(|i| i.entries.clone())
            .unwrap_or_default();
        let initial = compute(&entries);
        let signal = tx.signal(initial);
        tx.pending_derived.push((self.id, Derived { signal, compute }));
        signal
    }

    /// One entry by key, or `None` if it is absent.
    pub fn get(&self, tx: &Tx<'_>, key: impl Into<Value>) -> Option<T> {
        let key = key.into();
        tx.ctx
            .model
            .borrow()
            .get(&self.id)
            .and_then(|instances| instances.iter().find(|i| i.path == self.path))
            .and_then(|i| i.entries.iter().find(|(k, _, _)| *k == key))
            .map(|(_, variant, record)| T::from_parts(*variant, record))
    }

    /// The instance of this collection inside the copy keyed by `key`
    /// of the next enclosing For; chain for deeper nesting.
    pub fn at(&self, key: impl Into<Value>) -> Collection<T> {
        let mut path = self.path.clone();
        path.push(key.into());
        Collection {
            id: self.id,
            path,
            _element: PhantomData,
        }
    }
}

/// A For binds the collection itself — its template stamps per entry
/// of every instance — so handing it an `at(...)` handle is a bug.
fn assert_root<T: KayaSum>(collection: &Collection<T>) {
    assert!(
        collection.path.is_empty(),
        "kaya: for_each binds the collection itself, not an instance — drop the at(...)"
    );
}

/// One derived signal: recomputed from its collection's entries after every
/// mutation, written into the same transaction. Wire-level; Collection's
/// `derive` wraps the typed closure once.
#[derive(Clone)]
struct Derived {
    signal: SignalId,
    // Arc, not Rc: AppCtx crosses into the app thread once at spawn,
    // so every field must be Send (and Arc<T>: Send wants T: Sync).
    compute: std::sync::Arc<dyn Fn(&[(Value, u32, Record)]) -> Value + Send + Sync>,
}

/// One unit of posted work. `Send` because it crosses a thread boundary
/// to get here; the `Tx` it receives is made where it is used.
type PostedFn = Box<dyn for<'a, 'b> FnOnce(&'a mut Tx<'b>) -> () + Send>;

/// A handle for running work on the app thread from anywhere else.
///
/// Obtained with [`AppCtx::poster`], cheap to clone, and safe to send
/// wherever the work is.
///
/// ```no_run
/// # fn slow_read() -> String { String::new() }
/// # fn demo(ctx: &kaya::AppCtx, content: kaya::SignalId) {
/// let poster = ctx.poster();
/// std::thread::spawn(move || {
///     let data = slow_read();          // blocks this thread, nothing else
///     poster.post(move |tx| {          // back on the app thread
///         tx.write(content, data);
///     });
/// });
/// # }
/// ```
#[derive(Clone)]
pub struct Poster {
    queue: Arc<Mutex<Vec<PostedFn>>>,
    wake: Sender<Inbox>,
}

impl Poster {
    /// Queue `body` to run as a transaction on the app thread, soon.
    pub fn post(&self, body: impl for<'a, 'b> FnOnce(&'a mut Tx<'b>) + Send + 'static) {
        self.queue.lock().unwrap().push(Box::new(body));
        // The app thread is parked in recv(); posted work is not an
        // occurrence, so this is the only way it hears about it.
        let _ = self.wake.send(Inbox::Woken);
    }
}

/// This host's capabilities, constant for the process's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Whether [`Tx::create_window`] can materialize a second window.
    pub aux_windows: bool,
    /// Whether this process can post a local notification (docs/tasks-s3-plan.md N6).
    pub notifications: bool,
    /// Whether [`Tx::set_badge`] will show a number on the app's icon
    /// (docs/app-badge-plan.md).
    pub badge: bool,
    /// Whether [`Tx::show_emoji_picker`] opens a picker
    /// (docs/emoji-picker-plan.md).
    pub emoji_picker: bool,
    /// Whether [`NotificationRef::reply`] puts a text field on the
    /// notification (docs/notification-reply-plan.md).
    pub notification_reply: bool,
}

/// This host's capabilities. See [`Capabilities`].
pub fn capabilities() -> Capabilities {
    // Through the C export the other bindings call: one door, so a break
    // in it is a break for everyone rather than for everyone else.
    let bits = crate::capi::kaya_capabilities();
    Capabilities {
        aux_windows: bits & crate::capi::KAYA_CAP_AUX_WINDOWS != 0,
        notifications: bits & crate::capi::KAYA_CAP_NOTIFICATIONS != 0,
        badge: bits & crate::capi::KAYA_CAP_BADGE != 0,
        emoji_picker: bits & crate::capi::KAYA_CAP_EMOJI_PICKER != 0,
        notification_reply: bits & crate::capi::KAYA_CAP_NOTIFICATION_REPLY != 0,
    }
}

/// The app's own writable directory (docs/tasks-s4-plan.md P1).
pub fn app_data_dir() -> std::path::PathBuf {
    // THE SENTENCE IS FROZEN IN NINE (tools/check-sugar-surface.py's prefs
    // clause): the state with no directory is one a guest cannot plan
    // around, so every binding refuses in its own idiom with these bytes.
    // The FLOOR still answers 0 for "none".
    crate::prefs::app_data_dir().expect(
        "kaya: app_data_dir asked before the platform handed one over \
         (Android before attach)",
    )
}

/// The preference store (docs/tasks-s4-plan.md P3).
pub fn prefs() -> Prefs {
    Prefs { _private: () }
}

/// The handle [`prefs`] answers.
#[derive(Clone, Copy, Debug)]
pub struct Prefs {
    _private: (),
}

impl Prefs {
    pub fn get_string(&self, key: &str, default: &str) -> String {
        self.check(key);
        match crate::prefs::get(key) {
            Some(crate::prefs::PrefValue::Str(text)) => text,
            _ => default.to_owned(),
        }
    }

    pub fn get_i64(&self, key: &str, default: i64) -> i64 {
        self.check(key);
        match crate::prefs::get(key) {
            Some(crate::prefs::PrefValue::I64(value)) => value,
            _ => default,
        }
    }

    pub fn get_f64(&self, key: &str, default: f64) -> f64 {
        self.check(key);
        match crate::prefs::get(key) {
            Some(crate::prefs::PrefValue::F64(value)) => value,
            _ => default,
        }
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.check(key);
        match crate::prefs::get(key) {
            Some(crate::prefs::PrefValue::Bool(value)) => value,
            _ => default,
        }
    }

    pub fn set_string(&self, key: &str, value: &str) {
        self.write(key, crate::prefs::PrefValue::Str(value.to_owned()));
    }

    pub fn set_i64(&self, key: &str, value: i64) {
        self.write(key, crate::prefs::PrefValue::I64(value));
    }

    pub fn set_f64(&self, key: &str, value: f64) {
        self.write(key, crate::prefs::PrefValue::F64(value));
    }

    pub fn set_bool(&self, key: &str, value: bool) {
        self.write(key, crate::prefs::PrefValue::Bool(value));
    }

    pub fn remove(&self, key: &str) {
        self.check(key);
        self.refuse_reserved(key);
        crate::prefs::remove(key);
    }

    fn write(&self, key: &str, value: crate::prefs::PrefValue) {
        self.check(key);
        self.refuse_reserved(key);
        crate::prefs::set(key, value);
    }

    /// A key is NON-EMPTY UTF-8, and the empty one is refused LOUDLY in
    /// all nine (tools/check-sugar-surface.py freezes the sentence): the
    /// floor can only ignore it, because an `extern "C"` frame cannot
    /// unwind, and a write that vanishes with no error is the silent
    /// class. Reached by every read as well as every write.
    fn check(&self, key: &str) {
        assert!(!key.is_empty(), "kaya: a preference key must not be empty");
    }

    /// The nine bindings' one refusal, in Rust's idiom. Not the floor's
    /// `fault` report: a guest calling the sugar is on the app thread,
    /// which CAN unwind, so the panic is the legible answer here.
    fn refuse_reserved(&self, key: &str) {
        assert!(!crate::prefs::is_reserved(key), "{}", crate::prefs::reserved_refusal(key));
    }
}

/// The session store's app scope (docs/restoration-plan.md SR3): prefs'
/// four types with a session's lifetime, read before the first build.
pub fn session() -> Session {
    Session { scope: crate::session::Scope::App }
}

/// A window's session scope, discarded with the window (SR9).
pub fn window_session(window: WindowId) -> Session {
    Session { scope: crate::session::Scope::Window(window.0) }
}

/// A document's session scope, discarded with the document (SR9).
pub fn document_session(document: WindowId) -> Session {
    Session { scope: crate::session::Scope::Document(document.0) }
}

/// A redeemed reference: the file, and the token to keep, which is a new one
/// when the platform re-minted it (docs/restoration-plan.md SR11).
#[derive(Debug, Clone, PartialEq)]
pub struct Redeemed {
    pub file: crate::PickedFile,
    pub token: String,
}

/// Redeem a token [`crate::PickedFile::reference`] minted, at this launch or
/// an earlier one (SR11). A refusal names its branch (SR12) and does not
/// forget the token.
pub fn redeem(token: &str) -> Result<Redeemed, crate::ReferenceError> {
    crate::capi::redeem_reference(token).map(|(file, token)| Redeemed { file, token })
}

/// Release a reference from kaya's durable count (SR13).
pub fn forget(token: &str) {
    crate::capi::forget_reference(token)
}

/// Which launch this is (SR6): final before the first build.
pub fn restored() -> Restored {
    crate::session::restored()
}

/// One window as the last launch left it (docs/restoration-plan.md SR9).
/// The app recreates it from its scope's values and hands the id back
/// through [`WindowRef::restore`] / [`DocumentRef::restore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredWindow {
    pub id: WindowId,
    pub documents: Vec<WindowId>,
    pub active_document: Option<WindowId>,
    pub section: Option<WindowId>,
    pub depth: u32,
}

/// The windows the last launch left, the primary first; empty on a fresh
/// launch. A scope not taken back is discarded at the first idle after the
/// first build.
pub fn restored_windows() -> Vec<RestoredWindow> {
    crate::session::restored_shape()
        .into_iter()
        .map(|w| RestoredWindow {
            id: WindowId(w.window),
            documents: w.documents.into_iter().map(WindowId).collect(),
            active_document: w.active.map(WindowId),
            section: w.section.map(WindowId),
            depth: w.depth,
        })
        .collect()
}

pub use crate::session::Restored;

/// The handle [`session`] answers. Do not put secrets in it (SR7).
#[derive(Clone, Copy, Debug)]
pub struct Session {
    scope: crate::session::Scope,
}

impl Session {
    pub fn get_string(&self, key: &str, default: &str) -> String {
        match self.read(key) {
            Some(crate::prefs::PrefValue::Str(text)) => text,
            _ => default.to_owned(),
        }
    }

    pub fn get_i64(&self, key: &str, default: i64) -> i64 {
        match self.read(key) {
            Some(crate::prefs::PrefValue::I64(value)) => value,
            _ => default,
        }
    }

    pub fn get_f64(&self, key: &str, default: f64) -> f64 {
        match self.read(key) {
            Some(crate::prefs::PrefValue::F64(value)) => value,
            _ => default,
        }
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        match self.read(key) {
            Some(crate::prefs::PrefValue::Bool(value)) => value,
            _ => default,
        }
    }

    pub fn set_string(&self, key: &str, value: &str) {
        self.write(key, crate::prefs::PrefValue::Str(value.to_owned()));
    }

    pub fn set_i64(&self, key: &str, value: i64) {
        self.write(key, crate::prefs::PrefValue::I64(value));
    }

    pub fn set_f64(&self, key: &str, value: f64) {
        self.write(key, crate::prefs::PrefValue::F64(value));
    }

    pub fn set_bool(&self, key: &str, value: bool) {
        self.write(key, crate::prefs::PrefValue::Bool(value));
    }

    pub fn remove(&self, key: &str) {
        if let Err(why) = crate::session::remove(self.scope, key) {
            panic!("{why}");
        }
    }

    fn read(&self, key: &str) -> Option<crate::prefs::PrefValue> {
        assert!(!key.is_empty(), "{}", crate::session::empty_key_refusal());
        crate::session::get(self.scope, key)
    }

    /// The walls' sentences, raised in Rust's idiom (the app thread can unwind).
    fn write(&self, key: &str, value: crate::prefs::PrefValue) {
        if let Err(why) = crate::session::set(self.scope, key, value) {
            panic!("{why}");
        }
    }
}

/// One attribute over one span, in kaya's unit (docs/ranges-units.md §7);
/// `value` is "true" for the flags, a URL for a link, a kind for a block.
pub type Run = crate::protocol::TextRun;

/// One paragraph kind; drawn, never stored (docs/rich-text-plan.md R3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Body,
    Heading1,
    Heading2,
    Heading3,
    Quote,
    CodeBlock,
}

impl Block {
    pub fn name(self) -> &'static str {
        match self {
            Block::Body => "body",
            Block::Heading1 => "heading1",
            Block::Heading2 => "heading2",
            Block::Heading3 => "heading3",
            Block::Quote => "quote",
            Block::CodeBlock => "code_block",
        }
    }
}

/// A list item's kind, the value of a `list` run (docs/rich-document-plan.md
/// RD2); [`ListKind::None`] is the run's absence, as [`Block::Body`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    None,
    Bullet,
    Numbered,
    Check,
}

impl ListKind {
    pub fn name(self) -> &'static str {
        match self {
            ListKind::None => "none",
            ListKind::Bullet => "bullet",
            ListKind::Numbered => "numbered",
            ListKind::Check => "check",
        }
    }
}

/// A paragraph's alignment, the value of an `align` run (RD1);
/// [`ParagraphAlign::Start`] is the run's absence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParagraphAlign {
    Start,
    Center,
    End,
    Justify,
}

impl ParagraphAlign {
    pub fn name(self) -> &'static str {
        match self {
            ParagraphAlign::Start => "start",
            ParagraphAlign::Center => "center",
            ParagraphAlign::End => "end",
            ParagraphAlign::Justify => "justify",
        }
    }
}

/// A highlighter colour, the value of a `highlight` run
/// (docs/highlight-plan.md H1); [`HighlightColor::None`] is the run's absence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightColor {
    None,
    Yellow,
    Orange,
    Pink,
    Purple,
    Blue,
    Green,
}

impl HighlightColor {
    pub fn name(self) -> &'static str {
        match self {
            HighlightColor::None => "none",
            HighlightColor::Yellow => "yellow",
            HighlightColor::Orange => "orange",
            HighlightColor::Pink => "pink",
            HighlightColor::Purple => "purple",
            HighlightColor::Blue => "blue",
            HighlightColor::Green => "green",
        }
    }

    /// Every colour of the palette, in the spec's order.
    pub const ALL: [HighlightColor; 6] = [
        HighlightColor::Yellow,
        HighlightColor::Orange,
        HighlightColor::Pink,
        HighlightColor::Purple,
        HighlightColor::Blue,
        HighlightColor::Green,
    ];
}

/// A `.kdoc` file read (docs/rich-document-plan.md §4): the document, and
/// why it may only be read when it carries a name this kaya cannot keep
/// through an edit (RD8).
#[derive(Debug, Clone, PartialEq)]
pub struct Kdoc {
    pub document: Document,
    pub read_only: Option<String>,
}

/// A `rich` textarea's text and runs, kept current by the binding from the
/// edits it delivers (docs/rich-text-plan.md R1).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    pub text: String,
    pub runs: Vec<Run>,
    /// A `.kdoc`'s top-level members this kaya does not know, as one JSON
    /// object's text that `to_kdoc` writes back; empty when there are none
    /// (docs/rich-document-plan.md RD17).
    pub extra: String,
}

/// A mark or format attribute's VALUE: a `bool` for a flag attribute
/// ("bold", "italic", …), coerced to the wire's own `FLAG_VALUE` here at
/// the boundary, or a string for one that carries a value of its own
/// ("link", "block"). `Into` is Rust's overload, so `mark(0..6, "bold",
/// true)` and `mark(7..12, "link", url)` are the same call.
pub struct AttrValue(String);

impl From<bool> for AttrValue {
    fn from(on: bool) -> Self {
        AttrValue(if on { crate::protocol::FLAG_VALUE.to_owned() } else { "false".to_owned() })
    }
}

impl From<&str> for AttrValue {
    fn from(v: &str) -> Self {
        AttrValue(v.to_owned())
    }
}

impl From<String> for AttrValue {
    fn from(v: String) -> Self {
        AttrValue(v)
    }
}

impl From<&String> for AttrValue {
    fn from(v: &String) -> Self {
        AttrValue(v.clone())
    }
}

impl From<AttrValue> for String {
    fn from(v: AttrValue) -> Self {
        v.0
    }
}

impl Document {
    pub fn new(text: impl Into<String>) -> Self {
        Document { text: text.into(), runs: Vec::new(), extra: String::new() }
    }

    pub fn mark(
        mut self,
        range: std::ops::Range<usize>,
        name: &str,
        value: impl Into<AttrValue>,
    ) -> Self {
        self.runs.push(Run {
            range: range.start as u64..range.end as u64,
            name: name.to_owned(),
            value: value.into().into(),
        });
        self
    }

    pub fn bold(self, range: std::ops::Range<usize>) -> Self {
        self.mark(range, "bold", "true")
    }

    pub fn italic(self, range: std::ops::Range<usize>) -> Self {
        self.mark(range, "italic", "true")
    }

    pub fn underline(self, range: std::ops::Range<usize>) -> Self {
        self.mark(range, "underline", "true")
    }

    pub fn strike(self, range: std::ops::Range<usize>) -> Self {
        self.mark(range, "strike", "true")
    }

    pub fn code(self, range: std::ops::Range<usize>) -> Self {
        self.mark(range, "code", "true")
    }

    pub fn link(self, range: std::ops::Range<usize>, url: impl Into<String>) -> Self {
        self.mark(range, "link", url.into())
    }

    /// A paragraph's kind; the range covers whole paragraphs or is refused.
    pub fn block(self, range: std::ops::Range<usize>, kind: Block) -> Self {
        self.mark(range, "block", kind.name())
    }

    /// A list item over whole paragraphs (docs/rich-document-plan.md RD2).
    pub fn list(self, range: std::ops::Range<usize>, kind: ListKind) -> Self {
        self.mark(range, "list", kind.name())
    }

    /// An indent level, 1 to 8, over whole paragraphs (RD3).
    pub fn indent(self, range: std::ops::Range<usize>, level: u32) -> Self {
        self.mark(range, "indent", level.to_string())
    }

    /// A checklist item checked, over whole paragraphs.
    pub fn checked(self, range: std::ops::Range<usize>) -> Self {
        self.mark(range, "checked", "true")
    }

    /// A numbered list's first number, on its first item.
    pub fn start(self, range: std::ops::Range<usize>, first: u64) -> Self {
        self.mark(range, "start", first.to_string())
    }

    pub fn align(self, range: std::ops::Range<usize>, align: ParagraphAlign) -> Self {
        self.mark(range, "align", align.name())
    }

    /// A text colour, `#RRGGBB` as it reads on a light page (RD4, RD5).
    pub fn color(self, range: std::ops::Range<usize>, rgb: &str) -> Self {
        self.mark(range, "color", rgb.to_ascii_uppercase())
    }

    /// A highlighter's ground behind the range (docs/highlight-plan.md H7).
    pub fn highlight(self, range: std::ops::Range<usize>, color: HighlightColor) -> Self {
        self.mark(range, "highlight", color.name())
    }

    /// A `.kdoc` file's bytes read; refused in one sentence when they are not
    /// one, or name a newer major version (docs/rich-document-plan.md §4).
    pub fn from_kdoc(bytes: &[u8]) -> Result<Kdoc, String> {
        let read = crate::richdoc::kdoc::read(bytes)?;
        Ok(Kdoc { document: Document { text: read.text, runs: read.runs, extra: read.extra }, read_only: read.read_only })
    }

    /// The document as a `.kdoc` file, the same bytes in nine bindings
    /// (RD13). Panics naming the run when the document breaks a wall
    /// set_document holds.
    pub fn to_kdoc(&self) -> Vec<u8> {
        match crate::richdoc::kdoc::write(&self.text, &self.runs, &self.extra) {
            Ok(json) => json.into_bytes(),
            Err(why) => panic!("kaya: to_kdoc: {why}"),
        }
    }

    pub fn attr_at(&self, byte: usize, name: &str) -> Option<&str> {
        self.runs
            .iter()
            .find(|r| r.name == name && (r.range.start as usize) <= byte && byte < r.range.end as usize)
            .map(|r| r.value.as_str())
    }
}

/// The core's normal form (scene.rs, `RichDoc::normalize`), so the two agree.
fn normalize_runs(runs: Vec<Run>) -> Vec<Run> {
    let names: std::collections::BTreeSet<String> =
        runs.iter().map(|r| r.name.clone()).collect();
    let mut out: Vec<Run> = Vec::new();
    for name in names {
        let mut painted: Vec<Run> = Vec::new();
        for run in runs.iter().filter(|r| r.name == name) {
            if run.range.start >= run.range.end {
                continue;
            }
            let mut kept: Vec<Run> = Vec::new();
            for old in painted.drain(..) {
                if old.range.end <= run.range.start || old.range.start >= run.range.end {
                    kept.push(old);
                    continue;
                }
                if old.range.start < run.range.start {
                    kept.push(Run { range: old.range.start..run.range.start, ..old.clone() });
                }
                if old.range.end > run.range.end {
                    kept.push(Run { range: run.range.end..old.range.end, ..old.clone() });
                }
            }
            kept.push(run.clone());
            painted = kept;
        }
        painted.sort_by_key(|r| r.range.start);
        let mut merged: Vec<Run> = Vec::new();
        for run in painted {
            match merged.last_mut() {
                Some(last) if last.range.end == run.range.start && last.value == run.value => {
                    last.range.end = run.range.end;
                }
                _ => merged.push(run),
            }
        }
        out.extend(merged);
    }
    out.sort_by(|a, b| (a.range.start, &a.name).cmp(&(b.range.start, &b.name)));
    out
}

/// What provoked an edit the widget reports (docs/rich-text-plan.md §2;
/// the review page's ruling 3, 2026-09-14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditSource {
    User,
    ImeCommit,
    Paste,
    NativeUndo,
    Drop,
}

impl EditSource {
    pub fn name(self) -> &'static str {
        match self {
            EditSource::User => "user",
            EditSource::ImeCommit => "ime_commit",
            EditSource::Paste => "paste",
            EditSource::NativeUndo => "native_undo",
            EditSource::Drop => "drop",
        }
    }

    /// The wire's number; None for one this build does not know.
    pub(crate) fn from_wire(source: u32) -> Option<Self> {
        Some(match i64::from(source) {
            crate::wire::EDIT_SOURCE_USER => EditSource::User,
            crate::wire::EDIT_SOURCE_IME_COMMIT => EditSource::ImeCommit,
            crate::wire::EDIT_SOURCE_PASTE => EditSource::Paste,
            crate::wire::EDIT_SOURCE_NATIVE_UNDO => EditSource::NativeUndo,
            crate::wire::EDIT_SOURCE_DROP => EditSource::Drop,
            _ => return None,
        })
    }
}

/// Replace `start..end` with `inserted`, whose `runs` carry offsets
/// RELATIVE to the inserted text. `source` is what provoked an edit the
/// widget delivered and None on one the app builds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Edit {
    pub start: u64,
    pub end: u64,
    pub inserted: String,
    pub runs: Vec<Run>,
    pub source: Option<EditSource>,
}

impl Edit {
    pub fn insert(at: usize, text: impl Into<String>) -> Self {
        Edit { start: at as u64, end: at as u64, inserted: text.into(), ..Default::default() }
    }

    pub fn delete(range: std::ops::Range<usize>) -> Self {
        Edit { start: range.start as u64, end: range.end as u64, ..Default::default() }
    }

    pub fn replace(range: std::ops::Range<usize>, text: impl Into<String>) -> Self {
        Edit {
            start: range.start as u64,
            end: range.end as u64,
            inserted: text.into(),
            ..Default::default()
        }
    }

    /// One attribute over the INSERTED text's own offsets.
    pub fn mark(
        mut self,
        range: std::ops::Range<usize>,
        name: &str,
        value: impl Into<AttrValue>,
    ) -> Self {
        self.runs.push(Run {
            range: range.start as u64..range.end as u64,
            name: name.to_owned(),
            value: value.into().into(),
        });
        self
    }
}

/// A toolbar act over a range; `value` None is the attribute taken off.
#[derive(Debug, Clone, PartialEq)]
pub struct Format {
    pub start: u64,
    pub end: u64,
    pub name: String,
    pub value: Option<String>,
}

/// A rich textarea's selection and the attributes holding over ALL of it
/// (docs/phone-format-plan.md §3), in name order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub start: u64,
    pub end: u64,
    pub attrs: Vec<(String, String)>,
}

impl Selection {
    /// Whether `name` holds over the whole selection (at a caret: whether the
    /// next typed character takes it).
    pub fn has(&self, name: &str) -> bool {
        self.attrs.iter().any(|(n, _)| n == name)
    }

    /// The list kind every touched paragraph shares; None otherwise.
    pub fn list(&self) -> ListKind {
        let kind = self.attrs.iter().find(|(n, _)| n == "list").map(|(_, v)| v.as_str());
        [ListKind::Bullet, ListKind::Numbered, ListKind::Check]
            .into_iter()
            .find(|k| Some(k.name()) == kind)
            .unwrap_or(ListKind::None)
    }

    /// The alignment every touched paragraph shares; Start otherwise.
    pub fn paragraph_align(&self) -> ParagraphAlign {
        let kind = self.attrs.iter().find(|(n, _)| n == "align").map(|(_, v)| v.as_str());
        [ParagraphAlign::Center, ParagraphAlign::End, ParagraphAlign::Justify]
            .into_iter()
            .find(|a| Some(a.name()) == kind)
            .unwrap_or(ParagraphAlign::Start)
    }

    /// The colour holding over the whole selection, `#RRGGBB`.
    pub fn color(&self) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == "color").map(|(_, v)| v.as_str())
    }

    /// The highlight holding over the whole selection; None otherwise.
    pub fn highlight(&self) -> HighlightColor {
        let name = self.attrs.iter().find(|(n, _)| n == "highlight").map(|(_, v)| v.as_str());
        HighlightColor::ALL.into_iter().find(|c| Some(c.name()) == name).unwrap_or(HighlightColor::None)
    }

    /// The paragraph kind every touched paragraph shares; Body for body text
    /// and for paragraphs of different kinds.
    pub fn block(&self) -> Block {
        let kind = self.attrs.iter().find(|(n, _)| n == "block").map(|(_, v)| v.as_str());
        [Block::Heading1, Block::Heading2, Block::Heading3, Block::Quote, Block::CodeBlock]
            .into_iter()
            .find(|b| Some(b.name()) == kind)
            .unwrap_or(Block::Body)
    }

    fn of(range: &TextRange, attrs: &[(String, String)]) -> Selection {
        Selection { start: range.start, end: range.stop, attrs: attrs.to_vec() }
    }
}

pub struct AppCtx {
    open_transactions: Cell<usize>,
    loop_active: Cell<bool>,
    tasks_active: Cell<bool>,
    shutdown: Cell<bool>,
    replies: RefCell<tasks::Replies>,
    pub(crate) occurrences: Receiver<Inbox>,
    pub(crate) transactions: Sender<Transaction>,
    // Shared with every Poster, so a real lock — unlike every other field,
    // which is app-thread-only and uses Cell.
    posted: Arc<Mutex<Vec<PostedFn>>>,
    // How a Poster says "look at that queue": the app thread is parked in
    // `occurrences.recv()`, so the wake has to arrive there.
    wake: Sender<Inbox>,
    next_signal: Cell<u64>,
    // Live widgets AND template nodes, one sequence (DESIGN.md, Binding
    // conventions; tools/check-c-ids.py holds the hand-written tier).
    next_widget: Cell<u64>,
    next_alert: Cell<u64>,
    next_collection: Cell<u64>,
    // Menu items get their OWN id space: dispatch tables key by item id.
    next_menu_item: Cell<u64>,
    model: RefCell<HashMap<CollectionId, Vec<Instance>>>,
    // Collections declared inside a For's template: removing a parent entry
    // tears down every instance inside the copy, so the model needs the
    // same edge to purge along.
    children: RefCell<HashMap<CollectionId, Vec<CollectionId>>>,
    open_fors: RefCell<Vec<CollectionId>>,
    derived: RefCell<HashMap<CollectionId, Vec<Derived>>>,
    // The minter's counters: the highest I64 key each collection INSTANCE
    // has minted or absorbed. NOT part of the transaction journal — a
    // minted key is spent even if the transaction that spent it is
    // abandoned, so an id can never be handed out twice.
    fresh: RefCell<HashMap<CollectionId, Vec<(Vec<Value>, i64)>>>,
    // Each canvas's declared viewbox, so a redraw in a LATER transaction
    // need not repeat it (docs/canvas-plan.md §2.2).
    viewboxes: RefCell<HashMap<u64, Viewbox>>,
    // The binding's rich mirror, live textareas only (docs/rich-text-plan.md R1).
    documents: RefCell<HashMap<u64, Document>>,
    /// Template node -> (collection, field) for every `textarea_rich_bound`,
    /// so a copy's edit folds into its row (docs/rich-text-plan.md §19).
    document_binds: RefCell<HashMap<u64, (CollectionId, u32)>>,
    /// Players get their OWN id space (docs/media-plan.md §2), and the
    /// binding's mirror of each one's readings.
    next_player: Cell<u64>,
    players: RefCell<HashMap<u64, PlayerReading>>,
    /// Per player: the source changes committed, and the `source` of the
    /// last player_changed heard (app/media.rs's stale_player).
    player_sources: RefCell<HashMap<u64, (u32, u32)>>,
    /// Each player's tracks and current cue (docs/media-plan.md §3).
    player_tracks: RefCell<HashMap<u64, (crate::protocol::PlayerTracks, String)>>,
    /// docs/media-plan.md §8: readers, reads and images, each its own id
    /// space; the read each reader has in flight; the reads the app gave
    /// up, whose answers still in the channel it must not hear; and the
    /// images those answers carried, released by the next commit.
    next_reader: Cell<u64>,
    next_read: Cell<u64>,
    next_image: Cell<u64>,
    reads_in_flight: RefCell<HashMap<u64, u64>>,
    abandoned_reads: RefCell<std::collections::HashSet<u64>>,
    pending_ops: RefCell<Vec<TxOp>>,
    read_replies: RefCell<HashMap<u64, media::ReadReplyCell>>,
    /// docs/capture-plan.md: captures in their own id space, each one's
    /// readings, each kind's permission and the device list as last heard.
    next_capture: Cell<u64>,
    captures: RefCell<HashMap<u64, CaptureReading>>,
    capture_permissions: RefCell<HashMap<crate::protocol::CaptureKind, crate::protocol::Permission>>,
    capture_devices: RefCell<Vec<crate::protocol::CaptureDevice>>,
    /// docs/capture-plan.md §5: voice outputs in their own id space, and
    /// each one's route as last heard.
    next_voice: Cell<u64>,
    voices: RefCell<HashMap<u64, crate::protocol::VoiceRoute>>,
}

impl AppCtx {
    pub(crate) fn new(
        occurrences: Receiver<Inbox>,
        transactions: Sender<Transaction>,
        wake: Sender<Inbox>,
    ) -> Self {
        AppCtx {
            occurrences,
            transactions,
            posted: Arc::new(Mutex::new(Vec::new())),
            wake,
            open_transactions: Cell::new(0),
            loop_active: Cell::new(false),
            tasks_active: Cell::new(false),
            shutdown: Cell::new(false),
            replies: RefCell::new(tasks::Replies::default()),
            next_signal: Cell::new(1),
            next_widget: Cell::new(1),
            next_alert: Cell::new(1),
            next_collection: Cell::new(1),
            next_menu_item: Cell::new(1),
            model: RefCell::new(HashMap::new()),
            children: RefCell::new(HashMap::new()),
            open_fors: RefCell::new(Vec::new()),
            derived: RefCell::new(HashMap::new()),
            fresh: RefCell::new(HashMap::new()),
            viewboxes: RefCell::new(HashMap::new()),
            documents: RefCell::new(HashMap::new()),
            document_binds: RefCell::new(HashMap::new()),
            next_player: Cell::new(1),
            players: RefCell::new(HashMap::new()),
            player_sources: RefCell::new(HashMap::new()),
            player_tracks: RefCell::new(HashMap::new()),
            next_reader: Cell::new(1),
            next_read: Cell::new(1),
            next_image: Cell::new(1),
            reads_in_flight: RefCell::new(HashMap::new()),
            abandoned_reads: RefCell::new(std::collections::HashSet::new()),
            pending_ops: RefCell::new(Vec::new()),
            read_replies: RefCell::new(HashMap::new()),
            next_capture: Cell::new(1),
            captures: RefCell::new(HashMap::new()),
            capture_permissions: RefCell::new(HashMap::new()),
            capture_devices: RefCell::new(Vec::new()),
            next_voice: Cell::new(1),
            voices: RefCell::new(HashMap::new()),
        }
    }

    /// Block until the next occurrence arrives. A disconnected channel
    /// means the core is shutting down, which is an occurrence, not an
    /// error.
    pub fn next(&self) -> Occurrence {
        assert!(!self.tasks_active.get(), "kaya: a task scope is active; use tasks.next or tasks.next_occurrence");
        self.next_with(|| {})
    }

    fn next_with(&self, mut pump: impl FnMut()) -> Occurrence {
        assert_eq!(
            self.open_transactions.get(), 0,
            "kaya: cannot enter the occurrence loop with an open transaction; return from apply first"
        );
        assert!(!self.loop_active.replace(true), "kaya: cannot reenter the occurrence loop while it is running");
        let _entry = tasks::Reset(&self.loop_active);
        loop {
            if self.shutdown.get() {
                return Occurrence::Shutdown;
            }
            // Draining at the TOP is what makes the wake sufficient:
            // whatever brought this thread back looks here first.
            self.drain_posted();
            pump();
            if self.shutdown.get() {
                return Occurrence::Shutdown;
            }
            match self.occurrences.recv() {
                // The drain above already ran whatever the wake was about.
                Ok(Inbox::Woken) => continue,
                Ok(Inbox::Occ(occ)) => {
                    // Taken off the transport (crate::stall) HERE and not
                    // after the handler: a long handler is work, and one
                    // that never returns shows up as the NEXT occurrence
                    // going unclaimed.
                    crate::stall::taken();
                    if self.resolve_reply(&occ) {
                        continue;
                    }
                    if self.absorb_read(&occ) {
                        continue;
                    }
                    if self.stale_player(&occ) {
                        continue;
                    }
                    // An undo moved core state with no transaction, so the
                    // mirror follows HERE — the ONE place both the raw loop
                    // and Messages::next take occurrences from.
                    match &occ {
                        Occurrence::Undone { delta, .. } | Occurrence::Redone { delta, .. } => {
                            self.absorb_undo(delta)
                        }
                        // The one place both loops take occurrences from.
                        Occurrence::TextEdited { id, range, inserted, runs, .. } => {
                            self.absorb_edit(id.0, *range, inserted, runs)
                        }
                        Occurrence::TextFormatted { id, range, name, value } => {
                            self.absorb_format(id.0, *range, name, value.as_deref())
                        }
                        Occurrence::InstanceTextEdited { node, path, range, inserted, runs, .. } => {
                            self.fold_row_document(node.0, path, |doc| {
                                Self::fold_edit(doc, *range, inserted, runs)
                            })
                        }
                        Occurrence::InstanceTextFormatted { node, path, range, name, value } => {
                            self.fold_row_document(node.0, path, |doc| {
                                Self::fold_format(doc, *range, name, value.as_deref())
                            })
                        }
                        Occurrence::PlayerChanged { .. }
                        | Occurrence::PlayerPosition { .. }
                        | Occurrence::SeekCompleted { .. }
                        | Occurrence::PlayerTracks { .. }
                        | Occurrence::CaptionCue { .. } => self.absorb_player(&occ),
                        Occurrence::CaptureChanged { .. }
                        | Occurrence::CapturePermission { .. }
                        | Occurrence::CaptureDevices { .. } => self.absorb_capture(&occ),
                        Occurrence::VoiceChanged { .. } => self.absorb_voice(&occ),
                        _ => {}
                    }
                    return occ;
                }
                Err(_) => {
                    self.shutdown.set(true);
                    return Occurrence::Shutdown;
                }
            }
        }
    }

    /// The folded document; empty until the first edit or write.
    pub fn document(&self, widget: WidgetId) -> Document {
        self.documents.borrow().get(&widget.0).cloned().unwrap_or_default()
    }

    /// Seed from a write, so a read after [`Tx::set_document`] answers it.
    pub(crate) fn seed_document(&self, widget: u64, document: &Document) {
        self.documents.borrow_mut().insert(widget, document.clone());
    }

    /// `rich` and a plain text write move the mirror as they move the core's
    /// (scene.rs: the mirror lives while `rich` is on, and a text write on a
    /// rich widget is a whole-document write with no runs). Without it a block
    /// act after `set_text` snapped to the old text's paragraphs (docs/traps.md,
    /// the binding's document after set_text).
    fn mirror_write(&self, widget: u64, prop: Prop, value: &Value, seed: &str) {
        let mut documents = self.documents.borrow_mut();
        match (prop, value) {
            (Prop::Rich, Value::Bool(true)) => {
                documents.entry(widget).or_insert_with(|| Document::new(seed));
            }
            (Prop::Rich, Value::Bool(false)) => {
                documents.remove(&widget);
            }
            (Prop::Text, Value::Str(text)) => {
                if let Some(doc) = documents.get_mut(&widget) {
                    if doc.text != *text {
                        *doc = Document::new(text.as_str());
                    }
                }
            }
            _ => {}
        }
    }

    /// One delivered edit, folded by the core's own rules.
    fn absorb_edit(&self, widget: u64, range: TextRange, inserted: &str, runs: &[Run]) {
        let mut documents = self.documents.borrow_mut();
        let doc = documents.entry(widget).or_default();
        Self::fold_edit(doc, range, inserted, runs);
    }

    /// The core's own fold rule, over any document — a live mirror or a
    /// stamped copy's row field (docs/rich-text-plan.md §19).
    fn fold_edit(doc: &mut Document, range: TextRange, inserted: &str, runs: &[Run]) {
        let (start, end) = (range.start as usize, range.stop as usize);
        if end > doc.text.len() || !doc.text.is_char_boundary(start) || !doc.text.is_char_boundary(end)
        {
            // A mirror out of step with the core would panic in replace_range.
            doc.text = inserted.to_owned();
            doc.runs = runs.to_vec();
            return;
        }
        let shift = inserted.len() as i64 - (end - start) as i64;
        let moved = |offset: u64| -> u64 { (offset as i64 + shift) as u64 };
        let mut next: Vec<Run> = Vec::new();
        for run in &doc.runs {
            if (run.range.start as usize) < start {
                next.push(Run {
                    range: run.range.start..run.range.end.min(start as u64),
                    ..run.clone()
                });
            }
            if (run.range.end as usize) > end {
                next.push(Run {
                    range: moved(run.range.start.max(end as u64))..moved(run.range.end),
                    ..run.clone()
                });
            }
        }
        for run in runs {
            next.push(Run {
                range: run.range.start + start as u64..run.range.end + start as u64,
                ..run.clone()
            });
        }
        doc.text.replace_range(start..end, inserted);
        doc.runs = normalize_runs(next);
    }

    /// A ranged act's range in the fold's text: a `block` covers the whole
    /// paragraphs it touches, as the core snaps it (docs/rich-text-plan.md §17).
    fn ranged_act_bounds(&self, widget: u64, range: std::ops::Range<usize>, name: &str) -> TextRange {
        if !crate::richdoc::is_paragraph_attr(name) {
            return TextRange::new(range.start as u64, range.end as u64);
        }
        let docs = self.documents.borrow();
        let text = docs.get(&widget).map(|d| d.text.as_str()).unwrap_or("");
        let bytes = text.as_bytes();
        let start = range.start.min(bytes.len());
        let stop = range.end.min(bytes.len());
        let para_start = bytes[..start].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let para_end = bytes[stop..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| stop + i);
        TextRange::new(para_start as u64, para_end as u64)
    }

    fn absorb_format(&self, widget: u64, range: TextRange, name: &str, value: Option<&str>) {
        let mut documents = self.documents.borrow_mut();
        let doc = documents.entry(widget).or_default();
        Self::fold_format(doc, range, name, value);
    }

    fn fold_format(doc: &mut Document, range: TextRange, name: &str, value: Option<&str>) {
        let (start, end) = (range.start, range.stop);
        if start >= end {
            return;
        }
        let mut next: Vec<Run> = Vec::new();
        for run in std::mem::take(&mut doc.runs) {
            if run.name != name || run.range.end <= start || run.range.start >= end {
                next.push(run);
                continue;
            }
            if run.range.start < start {
                next.push(Run { range: run.range.start..start, ..run.clone() });
            }
            if run.range.end > end {
                next.push(Run { range: end..run.range.end, ..run.clone() });
            }
        }
        if let Some(value) = value {
            next.push(Run { range: start..end, name: name.to_owned(), value: value.to_owned() });
        }
        doc.runs = normalize_runs(next);
    }

    /// A stamped copy's edit or format act reaches its ROW's Document field
    /// (docs/rich-text-plan.md §19): the node is bound to (collection, field)
    /// by `textarea_rich_bound`, the occurrence's path names the row. A row
    /// that is gone has no field to fold into, and that is not a fault.
    fn fold_row_document(&self, node: u64, path: &[Value], fold: impl FnOnce(&mut Document)) {
        let Some((collection, field)) = self.document_binds.borrow().get(&node).copied() else {
            return;
        };
        let Some((last, ancestors)) = path.split_last() else { return };
        let mut model = self.model.borrow_mut();
        let Some(instances) = model.get_mut(&collection) else { return };
        let Some(instance) = instances.iter_mut().find(|i| i.path.as_slice() == ancestors) else {
            return;
        };
        let Some(entry) = instance.entries.iter_mut().find(|(key, _, _)| key == last) else {
            return;
        };
        let Some(slot) = entry.2.get_mut(field as usize) else { return };
        let mut doc = match &*slot {
            Value::Blob(b) => Document::from_blob(b),
            _ => Document::default(),
        };
        fold(&mut doc);
        *slot = Value::Blob(crate::protocol::Blob::from(&doc));
    }

    /// Fold an undo's payload into the collection mirror. Core-authoritative,
    /// so nothing here re-derives; signals and text are not mirrored.
    ///
    /// NO DERIVED RECOMPUTE HERE: the core has already restored it, and one
    /// here would write a value the ledger never banked (docs/deferred.md's
    /// one residual).
    fn absorb_undo(&self, delta: &crate::protocol::UndoDelta) {
        let mut model = self.model.borrow_mut();
        for entry in &delta.entries {
            let instances = model.entry(entry.collection).or_default();
            let at = match instances.iter().position(|i| i.path == entry.path) {
                Some(at) => at,
                None => {
                    instances.push(Instance {
                        path: entry.path.clone(),
                        entries: Vec::new(),
                    });
                    instances.len() - 1
                }
            };
            let table = &mut instances[at].entries;
            match &entry.state {
                Some((variant, record)) => {
                    match table.iter_mut().find(|(k, _, _)| k == &entry.key) {
                        Some((_, v, r)) => {
                            *v = *variant;
                            *r = record.clone();
                        }
                        None => table.push((entry.key.clone(), *variant, record.clone())),
                    }
                }
                None => table.retain(|(k, _, _)| k != &entry.key),
            }
        }
        for order in &delta.orders {
            let Some(instances) = model.get_mut(&order.collection) else {
                continue;
            };
            let Some(instance) = instances.iter_mut().find(|i| i.path == order.path) else {
                continue;
            };
            // Position by the payload's list, keeping anything the
            // payload does not name at the end: an entry it never mentions
            // is one this undo did not touch.
            let mut sorted: Vec<(Value, u32, Record)> = Vec::with_capacity(instance.entries.len());
            for key in &order.keys {
                if let Some(at) = instance.entries.iter().position(|(k, _, _)| k == key) {
                    sorted.push(instance.entries.remove(at));
                }
            }
            sorted.append(&mut instance.entries);
            instance.entries = sorted;
        }
    }

    /// Run everything posted, each in its own transaction, in order.
    ///
    /// The batch is taken and the lock released BEFORE any of it runs, so
    /// a closure that posts again lands in the NEXT batch. Holding the
    /// lock across the calls would let a self-posting closure drain
    /// forever and starve the occurrence channel.
    fn drain_posted(&self) {
        let batch = std::mem::take(&mut *self.posted.lock().unwrap());
        for f in batch {
            self.apply(|tx| f(tx));
        }
    }

    /// A handle for reaching this app thread from another thread.
    pub fn poster(&self) -> Poster {
        Poster {
            queue: Arc::clone(&self.posted),
            wake: self.wake.clone(),
        }
    }

    /// docs/async-dialogs-plan.md section 2.4.
    ///
    /// ```compile_fail,E0624
    /// async fn held(ctx: &kaya::AppCtx) {
    ///     let tx = ctx.begin();
    ///     std::future::pending::<()>().await;
    ///     tx.commit();
    /// }
    /// ```
    ///
    /// ```compile_fail,E0728
    /// fn await_inside(ctx: &kaya::AppCtx) {
    ///     ctx.apply(|_| { std::future::pending::<()>().await; });
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// async fn escaped(ctx: &kaya::AppCtx) {
    ///     let future = ctx.apply(|tx| async move {
    ///         std::future::pending::<()>().await;
    ///         std::hint::black_box(tx);
    ///     });
    ///     future.await;
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// fn escaped(ctx: &kaya::AppCtx) {
    ///     let _tx = ctx.apply(|tx| tx);
    /// }
    /// ```
    ///
    /// ```compile_fail,E0521
    /// fn escaped(ctx: &kaya::AppCtx) {
    ///     let mut saved = None;
    ///     ctx.apply(|tx| { saved = Some(tx); });
    /// }
    /// ```
    ///
    /// ```compile_fail,E0507
    /// fn escaped(ctx: &kaya::AppCtx) {
    ///     let _tx = ctx.apply(|tx| *tx);
    /// }
    /// ```
    ///
    /// ```
    /// async fn scoped(ctx: &kaya::AppCtx) {
    ///     let local = std::rc::Rc::new(7);
    ///     let value = ctx.apply(|tx| { std::hint::black_box(tx); *local });
    ///     std::future::pending::<()>().await;
    ///     ctx.apply(|tx| { std::hint::black_box((tx, value, local)); });
    /// }
    /// ```
    pub fn apply<R>(&self, body: impl FnOnce(&mut Tx<'_>) -> R) -> R {
        let mut tx = self.begin();
        let out = body(&mut tx);
        tx.commit();
        out
    }

    fn begin(&self) -> Tx<'_> {
        self.open_transactions.set(self.open_transactions.get() + 1);
        Tx {
            ctx: self,
            ops: Vec::new(),
            journal: Vec::new(),
            pending_derived: Vec::new(),
            parents: Vec::new(),
            committed: false,
        }
    }

    fn alloc_signal(&self) -> SignalId {
        let id = self.next_signal.get();
        self.next_signal.set(id + 1);
        SignalId(id)
    }

    fn alloc_alert(&self) -> AlertId {
        let id = self.next_alert.get();
        self.next_alert.set(id + 1);
        AlertId(id)
    }

    /// File dialogs share the alert counter: both are
    /// one-live-per-process request ids that retire with their result, so
    /// one monotonic space keeps a stray id from naming the wrong kind.
    fn alloc_file_dialog(&self) -> crate::protocol::FileDialogId {
        let id = self.next_alert.get();
        self.next_alert.set(id + 1);
        crate::protocol::FileDialogId(id)
    }

    /// Toasts share it too (docs/toast-plan.md T1).
    fn alloc_toast(&self) -> crate::protocol::ToastId {
        let id = self.next_alert.get();
        self.next_alert.set(id + 1);
        crate::protocol::ToastId(id)
    }

    /// Clipboard reads share the same counter, for the same reason:
    /// a request id that retires with its one answer.
    fn alloc_clip_read(&self) -> u64 {
        let id = self.next_alert.get();
        self.next_alert.set(id + 1);
        id
    }

    fn alloc_widget(&self) -> WidgetId {
        let id = self.next_widget.get();
        self.next_widget.set(id + 1);
        WidgetId(id)
    }

    fn alloc_collection(&self) -> CollectionId {
        let id = self.next_collection.get();
        self.next_collection.set(id + 1);
        CollectionId(id)
    }

    fn alloc_node(&self) -> TemplateNodeId {
        let id = self.next_widget.get();
        self.next_widget.set(id + 1);
        TemplateNodeId(id)
    }

    fn alloc_menu_item(&self) -> MenuItemId {
        let id = self.next_menu_item.get();
        self.next_menu_item.set(id + 1);
        MenuItemId(id)
    }

    /// One instance's counter, made on first ask. Split out because the
    /// mint and the absorb share the lookup and neither may hold the
    /// borrow across the other.
    fn with_counter<R>(
        &self,
        collection: CollectionId,
        path: &[Value],
        body: impl FnOnce(&mut i64) -> R,
    ) -> R {
        let mut fresh = self.fresh.borrow_mut();
        let instances = fresh.entry(collection).or_default();
        let at = match instances.iter().position(|(p, _)| p == path) {
            Some(at) => at,
            None => {
                instances.push((path.to_vec(), 0));
                instances.len() - 1
            }
        };
        body(&mut instances[at].1)
    }

    /// The next fresh key for one instance: counter+1, and the counter keeps
    /// it. Monotonic by construction — nothing writes it downwards.
    fn mint_key(&self, collection: CollectionId, path: &[Value]) -> i64 {
        self.with_counter(collection, path, |counter| {
            *counter += 1;
            *counter
        })
    }

    /// An explicit key, shown to the minter on its way into the table. A
    /// numeric key at or above the counter carries it up; anything else
    /// cannot collide with an I64 and moves nothing.
    fn absorb_key(&self, collection: CollectionId, path: &[Value], key: &Value) {
        let Value::I64(n) = *key else { return };
        self.with_counter(collection, path, |counter| *counter = (*counter).max(n));
    }

    /// A collection declared inside a For's template is torn down with
    /// its copies: record the edge so the model purges along it.
    fn register_collection(&self, id: CollectionId) {
        if let Some(&parent) = self.open_fors.borrow().last() {
            self.children.borrow_mut().entry(parent).or_default().push(id);
        }
    }
}

/// A container's cross-axis child placement — the align spec enum,
/// language-native. Baseline is rows-only (the scene rejects it on
/// columns at the root). Rides the wire as I64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    Baseline,
}

impl Align {
    fn wire(self) -> i64 {
        match self {
            Align::Start => 0,
            Align::Center => 1,
            Align::End => 2,
            Align::Stretch => 3,
            Align::Baseline => 4,
        }
    }
}

/// What a FILLED container's surface means (docs/tints-plan.md T1): each
/// backend lowers it to the platform's own fill and foreground pair, so it
/// holds in dark mode and the contrast settings. Rides the wire as I64.
/// A label takes the tint's standalone colour instead (Y7), `None` its
/// untinted text; `Overlay` is the platform's panel over media (Y3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    None,
    Accent,
    Success,
    Warning,
    Critical,
    Neutral,
    Overlay,
    /// The overlay panel as a scrim, clear where it faces into the picture
    /// and darkening toward the picture's edge it sits against, kaya
    /// choosing the darkness (docs/layering-plan.md LY9).
    OverlayFade,
}

impl Tint {
    fn wire(self) -> i64 {
        match self {
            Tint::None => 0,
            Tint::Accent => 1,
            Tint::Success => 2,
            Tint::Warning => 3,
            Tint::Critical => 4,
            Tint::Neutral => 5,
            Tint::Overlay => 6,
            Tint::OverlayFade => 8,
        }
    }

    fn from_wire(n: i64) -> Option<Tint> {
        [Tint::None, Tint::Accent, Tint::Success, Tint::Warning, Tint::Critical, Tint::Neutral, Tint::Overlay, Tint::OverlayFade]
            .into_iter()
            .find(|t| t.wire() == n)
    }
}

/// An image's clip (docs/styling-pass-plan.md Y6): `Rounded` is the
/// platform's own medium corner, `Circle` the inscribed circle, covering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Rect,
    Rounded,
    Circle,
}

impl Shape {
    fn wire(self) -> i64 {
        match self {
            Shape::Rect => crate::wire::SHAPE_RECT,
            Shape::Rounded => crate::wire::SHAPE_ROUNDED,
            Shape::Circle => crate::wire::SHAPE_CIRCLE,
        }
    }
}

/// Where an overlay of a layers container sits in its base's box
/// (docs/layering-plan.md LY3): leading and trailing follow the layout
/// direction. An overlay with none sits at the centre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    TopLeading,
    Top,
    TopTrailing,
    Leading,
    Center,
    Trailing,
    BottomLeading,
    Bottom,
    BottomTrailing,
}

impl Place {
    fn wire(self) -> i64 {
        self as i64 + 1
    }
}

/// A container's arrangement axis (docs/adaptive-layout-plan.md D1/D2):
/// row and column are one node this parameterizes, and the prop is mutable,
/// so a breakpoint diff or a handler toggle is an ordinary property write.
/// Rides the wire as I64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    fn wire(self) -> i64 {
        match self {
            Axis::Horizontal => 0,
            Axis::Vertical => 1,
        }
    }
}

/// A window's named size class: the vocabulary a breakpoint speaks, in
/// place of an author-invented width. On iOS `Compact` is the platform's
/// own horizontal size class, everywhere else the window is compact below
/// the kaya-owned 600-point boundary (wire::SIZE_CLASS_COMPACT_BELOW).
/// Rides the wire as I64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeClass {
    Compact,
}

impl SizeClass {
    fn wire(self) -> i64 {
        match self {
            SizeClass::Compact => i64::from(crate::wire::SIZE_CLASS_COMPACT),
        }
    }
}

/// The setters one breakpoint applies (docs/adaptive-layout-plan.md D3),
/// recorded by [`Tx::breakpoint_when`]'s build closure. Axis alone until
/// the ruled list widens (the root enforces it).
pub struct BreakpointSetters {
    setters: Vec<(WidgetId, Prop, Value)>,
}

impl BreakpointSetters {
    /// Set this container's axis while the breakpoint holds.
    pub fn axis(&mut self, widget: WidgetId, axis: Axis) {
        self.setters
            .push((widget, Prop::Axis, Value::I64(axis.wire())));
    }

    /// Set this grid's column count while the breakpoint holds (ruled
    /// 2026-09-05: a three-column form folds to one on a phone).
    pub fn columns(&mut self, widget: WidgetId, columns: usize) {
        self.setters
            .push((widget, Prop::Columns, Value::F64(columns as f64)));
    }
}

/// A just-built widget: the chain handle every live-zone constructor
/// returns. It reborrows the transaction, so it lives at most to the end of
/// its statement — chain construction props on it and end with
/// [`Widget::id`] where the handle must outlive the chain. A container's
/// body result rides along as `out`.
/// A container's inset (docs/styling-plan.md D3): `8.0` for all four sides,
/// or `(6.0, 14.0)` for the top and bottom, then the leading and trailing
/// sides, as CSS padding's two-value form reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inset {
    pub vertical: f64,
    pub horizontal: Option<f64>,
}

impl From<f64> for Inset {
    fn from(pad: f64) -> Self {
        Inset { vertical: pad, horizontal: None }
    }
}

impl From<(f64, f64)> for Inset {
    fn from((vertical, horizontal): (f64, f64)) -> Self {
        Inset { vertical, horizontal: Some(horizontal) }
    }
}

pub struct Widget<'t, 'b, R = ()> {
    out: R,
    id: WidgetId,
    tx: &'t mut Tx<'b>,
}

impl<'t, 'b, R> Widget<'t, 'b, R> {
    /// This widget's flex weight — the chained spelling of [`Tx::grow`].
    pub fn grow(self, weight: f64) -> Self {
        self.tx.grow(self.id, weight);
        self
    }

    /// Whether this widget spans its container's cross axis — a column's
    /// width, a row's height — whatever the container's `align`
    /// (docs/layout-knobs-plan.md §1). Unset, the kind's own default holds:
    /// a scroll, a text field in a column and a crossing container span,
    /// everything else hugs.
    pub fn fill(self, on: bool) -> Self {
        self.tx.fill(self.id, on);
        self
    }

    /// Stack this row's children vertically while the window's size class
    /// is `when` — [`Tx::breakpoint_when`] chained
    /// (docs/adaptive-layout-plan.md D3). The root refuses a non-container
    /// target at batch.
    pub fn stack_when(self, when: SizeClass) -> Self {
        let id = self.id;
        self.tx.breakpoint_when(when, |bp| {
            bp.axis(id, Axis::Vertical);
        });
        self
    }

    /// As many columns as fit this grid's width at `min_width` DIP each
    /// (docs/layout-knobs-plan.md §3).
    pub fn columns_auto(self, min_width: f64) -> Self {
        self.tx.columns_auto(self.id, min_width);
        self
    }

    /// A row that flows onto the next line when it runs out of width
    /// (docs/layout-knobs-plan.md §2).
    pub fn wrap(self, on: bool) -> Self {
        self.tx.wrap(self.id, on);
        self
    }

    /// Lay this grid out in `columns` columns while the window's size class
    /// is `when` — [`Tx::breakpoint_when`] chained; the authored count
    /// returns when the class does. The root refuses a non-grid target.
    pub fn columns_when(self, when: SizeClass, columns: usize) -> Self {
        let id = self.id;
        self.tx.breakpoint_when(when, |bp| {
            bp.columns(id, columns);
        });
        self
    }

    /// This container's inter-child gap — [`Tx::spacing`] chained.
    pub fn spacing(self, gap: f64) -> Self {
        self.tx.spacing(self.id, gap);
        self
    }

    /// This container's own padding — the chained spelling of
    /// [`Tx::inset`]. The window's inset is [`WindowRef::inset`]; this is
    /// the same number one level down.
    pub fn inset(self, pad: impl Into<Inset>) -> Self {
        self.tx.inset(self.id, pad);
        self
    }

    /// This textarea is one line tall at rest and grows with its text to
    /// `lines` lines, then scrolls; this label is drawn in at most `lines`
    /// lines, the rest truncated — [`Tx::max_lines`] chained.
    pub fn max_lines(self, lines: u32) -> Self {
        self.tx.max_lines(self.id, lines);
        self
    }

    /// This textarea numbers its lines in a gutter — [`Tx::line_numbers`] chained.
    pub fn line_numbers(self, on: bool) -> Self {
        self.tx.line_numbers(self.id, on);
        self
    }

    /// This label, entry or textarea draws in the platform's monospaced face
    /// — [`Tx::monospaced`] chained.
    pub fn monospaced(self, on: bool) -> Self {
        self.tx.monospaced(self.id, on);
        self
    }

    /// This label, entry or textarea draws in an installed family —
    /// [`Tx::family`] chained.
    pub fn family(self, name: impl Into<LiveSource<StrKind>>) -> Self {
        self.tx.family(self.id, name);
        self
    }

    /// This label, entry or textarea at a multiple of the platform's size
    /// — [`Tx::text_scale`] chained.
    pub fn text_scale(self, scale: impl Into<LiveSource<F64Kind>>) -> Self {
        self.tx.text_scale(self.id, scale);
        self
    }

    /// This label, entry or textarea at a face weight — [`Tx::font_weight`] chained.
    pub fn font_weight(self, weight: u16) -> Self {
        self.tx.font_weight(self.id, weight);
        self
    }

    /// This label, entry or textarea slanted — [`Tx::font_italic`] chained.
    pub fn font_italic(self, on: bool) -> Self {
        self.tx.font_italic(self.id, on);
        self
    }

    /// This label, entry or textarea at a face width — [`Tx::font_width`] chained.
    pub fn font_width(self, width: u8) -> Self {
        self.tx.font_width(self.id, width);
        self
    }

    /// This scroll keeps its end in view while its content grows —
    /// [`Tx::follows_end`] chained.
    pub fn follows_end(self, on: bool) -> Self {
        self.tx.follows_end(self.id, on);
        self
    }

    /// This container's arrangement axis, or the direction this scroll
    /// scrolls — [`Tx::axis`] chained.
    pub fn axis(self, axis: Axis) -> Self {
        self.tx.axis(self.id, axis);
        self
    }

    /// This container filled with a platform tint — [`Tx::filled`] chained.
    pub fn filled(self, tint: Tint) -> Self {
        self.tx.filled(self.id, tint);
        self
    }

    /// This container's gradient ground — [`Tx::ground_gradient`] chained.
    pub fn ground_gradient(self, color: impl Into<LiveSource<ColorKind>>) -> Self {
        self.tx.ground_gradient(self.id, color);
        self
    }

    /// This container filled with the app's own colour, kaya choosing the
    /// text colour on it (docs/looks-plan.md §3.2); [`Tx::filled_color`] chained.
    pub fn filled_color(self, color: impl Into<LiveSource<ColorKind>>) -> Self {
        self.tx.filled_color(self.id, color);
        self
    }

    /// This container's image ground — [`Tx::ground_image`] chained.
    pub fn ground_image(self, bytes: impl Into<LiveSource<BlobKind>>) -> Self {
        self.tx.ground_image(self.id, bytes);
        self
    }

    /// This image's clip — [`Tx::shape`] chained.
    pub fn shape(self, shape: Shape) -> Self {
        self.tx.shape(self.id, shape);
        self
    }

    /// This overlay's position in its layers container's box — [`Tx::place`] chained.
    pub fn place(self, place: Place) -> Self {
        self.tx.place(self.id, place);
        self
    }

    /// This label's standalone tint — [`Tx::tint`] chained.
    pub fn tint(self, tint: impl Into<LiveSource<TintKind>>) -> Self {
        self.tx.tint(self.id, tint);
        self
    }

    /// This activatable container wears the platform's selected surface —
    /// [`Tx::selected`] chained.
    pub fn selected(self, on: impl Into<LiveSource<BoolKind>>) -> Self {
        self.tx.selected(self.id, on);
        self
    }

    /// [`Tx::hidden`] chained.
    pub fn hidden(self, on: impl Into<LiveSource<BoolKind>>) -> Self {
        self.tx.hidden(self.id, on);
        self
    }

    /// This row or column takes a click as a whole and means `msg`
    /// (docs/styling-pass-plan.md Y4): a button to assistive technology, the
    /// platform's press, hover and selected surface. Registering the message
    /// and declaring the container activatable are one act.
    pub fn on_activate<M: Clone + 'static>(self, msgs: &Messages<M>, msg: M) -> Self {
        msgs.register_activate(self.id, msg);
        self.tx.set(self.id, Prop::Activatable, true);
        self
    }

    /// The user picked this row or column and it means `msg`
    /// (docs/styling-pass-plan.md Y4, AMENDED 2026-10-17); the container is
    /// activatable in the same act. The app writes `selected` itself.
    pub fn on_select<M: Clone + 'static>(self, msgs: &Messages<M>, msg: M) -> Self {
        msgs.register_select(self.id, msg);
        self.tx.set(self.id, Prop::Activatable, true);
        self
    }

    /// This image's bound in points — [`Tx::max_width`] chained.
    pub fn max_width(self, points: f64) -> Self {
        self.tx.max_width(self.id, points);
        self
    }

    /// This image's bound in points — [`Tx::max_height`] chained.
    pub fn max_height(self, points: f64) -> Self {
        self.tx.max_height(self.id, points);
        self
    }

    /// What this image is waiting for — [`Tx::phase`] chained.
    pub fn phase(self, phase: impl Into<LiveSource<ImagePhaseKind>>) -> Self {
        self.tx.phase(self.id, phase);
        self
    }

    /// This container's cross-axis child placement — [`Tx::align`] chained.
    pub fn align(self, align: Align) -> Self {
        self.tx.align(self.id, align);
        self
    }

    /// This widget's accessibility identifier — [`Tx::a11y_id`] chained.
    pub fn a11y_id(self, id: impl Into<LiveSource<StrKind>>) -> Self {
        self.tx.a11y_id(self.id, id);
        self
    }

    /// This canvas draws at its viewbox with no coercion (docs/canvas-plan.md §3.2.1).
    pub fn fixed(self) -> Self {
        self.tx.size_policy(self.id, crate::wire::SIZE_POLICY_FIXED);
        self
    }

    /// This canvas's drawing is a function of its size (docs/canvas-plan.md
    /// §3.2.1); the binding opens the transaction, not the guest (tools/check-ambient-tx.py).
    pub fn on_draw<M>(
        self,
        msgs: &Messages<M>,
        f: impl Fn(&mut Draw, Viewbox) + 'static,
    ) -> Self {
        msgs.register_draw(
            self.id,
            crate::wire::SIZE_POLICY_REDRAW,
            Box::new(move |d, size, _| f(d, size)),
        );
        self.tx.size_policy(self.id, crate::wire::SIZE_POLICY_REDRAW);
        self
    }

    /// The same, on the platform's FRAME CLOCK: `f` is handed the assigned
    /// size and the frame's time in seconds (§15.4). THE TIME IS THE
    /// PLATFORM'S — under the harness it is the core's deterministic step,
    /// advanced by a verb, so a leg's frame count is part of the scene.
    pub fn on_tick<M>(
        self,
        msgs: &Messages<M>,
        f: impl Fn(&mut Draw, Viewbox, f64) + 'static,
    ) -> Self {
        msgs.register_draw(self.id, crate::wire::SIZE_POLICY_TICK, Box::new(f));
        self.tx.size_policy(self.id, crate::wire::SIZE_POLICY_TICK);
        self
    }

    /// What this widget accepts from a paste. A SET, so a kind cannot be
    /// named twice: the root refuses a duplicate rather than letting one
    /// silently win.
    pub fn accepts(self, kinds: &[Accepts<'_>]) -> Self {
        let list: Vec<&str> = kinds.iter().map(|k| k.token()).collect();
        self.tx.accepts(self.id, &list.join(" "));
        self
    }

    /// This widget receives drops with these operations; declare
    /// [`Self::accepts`] first, that list is what it takes.
    pub fn drop_target(self, ops: &[Op]) -> Self {
        self.tx.drop_target(self.id, ops);
        self
    }

    /// This widget's HELP TEXT (docs/tooltip-plan.md): one short sentence
    /// saying what the control is or does, offered by each platform in its
    /// own way — a tooltip on hover and keyboard focus on the desktops,
    /// on long press where the toolkit does that, and to the assistive
    /// reader everywhere. An authored `a11y_hint` still wins the hint slot.
    pub fn help(self, text: impl Into<LiveSource<StrKind>>) -> Self {
        self.tx.help(self.id, text);
        self
    }

    /// The prompt this field shows while empty — [`Tx::placeholder`] chained.
    pub fn placeholder(self, text: impl Into<LiveSource<StrKind>>) -> Self {
        self.tx.placeholder(self.id, text);
        self
    }

    /// What this field holds — [`Tx::content_type`] chained.
    pub fn content_type(self, content: crate::protocol::ContentType) -> Self {
        self.tx.content_type(self.id, content);
        self
    }

    /// An expander's second header line — [`Tx::summary`] chained.
    pub fn summary(self, text: impl Into<LiveSource<StrKind>>) -> Self {
        self.tx.summary(self.id, text);
        self
    }

    /// Whether an expander's body shows — [`Tx::expanded`] chained.
    pub fn expanded(self, on: impl Into<LiveSource<BoolKind>>) -> Self {
        self.tx.expanded(self.id, on);
        self
    }

    /// Whether this secure field shows its text — [`Tx::revealed`] chained.
    pub fn revealed(self, on: bool) -> Self {
        self.tx.revealed(self.id, on);
        self
    }

    /// This secure field carries the platform's own show/hide toggle —
    /// [`Tx::revealable`] chained.
    pub fn revealable(self) -> Self {
        self.tx.revealable(self.id);
        self
    }

    /// This image, video view or canvas bleeds to the window's edge —
    /// [`Tx::bleed`] chained.
    pub fn bleed(self) -> Self {
        self.tx.bleed(self.id);
        self
    }

    /// A `role link` label's destination (docs/tasks-s2-plan.md T3).
    pub fn href(self, url: impl Into<LiveSource<StrKind>>) -> Self {
        self.tx.href(self.id, url);
        self
    }

    /// This textarea carries attribute runs: [`Tx::set_document`],
    /// [`Tx::apply_edit`], [`Messages::on_edit`] (docs/rich-text-plan.md R1).
    pub fn rich(self) -> Self {
        self.tx.set(self.id, Prop::Rich, true);
        self
    }

    /// This textarea SUBMITS on Return (docs/submit-plan.md S2): Return
    /// publishes [`Messages::on_submit`] and Shift+Return inserts the
    /// newline; the phone keyboard's key says Send. Off, Return is a newline.
    pub fn submits(self) -> Self {
        self.tx.set(self.id, Prop::Submits, true);
        self
    }

    /// The app owns this rich textarea's undo (docs/rich-text-plan.md R6,
    /// §14): the native stack is off, and Edit>Undo/Redo reach the app
    /// through the role item's own `on_activate` while [`Tx::can_undo`] /
    /// [`Tx::can_redo`] say whether they are enabled.
    pub fn own_undo(self) -> Self {
        self.tx.set(self.id, Prop::OwnUndo, true);
        self
    }

    /// This widget's spoken accessibility label — [`Tx::a11y_label`]
    /// chained.
    pub fn a11y_label(self, label: impl Into<LiveSource<StrKind>>) -> Self {
        self.tx.a11y_label(self.id, label);
        self
    }

    /// What activating this widget does — [`Tx::a11y_hint`] chained.
    pub fn a11y_hint(self, hint: impl Into<LiveSource<StrKind>>) -> Self {
        self.tx.a11y_hint(self.id, hint);
        self
    }

    /// Semantic emphasis: what this widget means, never how it looks
    /// (docs/styling-plan.md D4).
    pub fn role(self, role: crate::Role) -> Self {
        self.tx.set(self.id, Prop::Role, role as i64);
        self
    }

    /// An icon-only button: the platform's glyph for `symbol`, the title
    /// kept as its accessible name (docs/composer-plan.md §2).
    pub fn symbol(self, symbol: crate::Symbol) -> Self {
        self.tx.set(self.id, Prop::Symbol, symbol as i64);
        self
    }

    /// This symbol button draws its title beside the glyph rather than in
    /// its place (docs/composer-plan.md §2).
    pub fn titled(self) -> Self {
        self.tx.set(self.id, Prop::Titled, true);
        self
    }

    /// A date picker's inclusive lower bound (docs/datetime-plan.md D4).
    pub fn min_date(self, date: crate::Date) -> Self {
        self.tx.set(self.id, Prop::MinDate, date);
        self
    }

    /// A date picker's inclusive upper bound.
    pub fn max_date(self, date: crate::Date) -> Self {
        self.tx.set(self.id, Prop::MaxDate, date);
        self
    }

    /// A time picker's minute granularity: 1, 5, 10, 15 or 30 (D3).
    pub fn minute_step(self, minutes: u8) -> Self {
        self.tx.set(self.id, Prop::MinuteStep, minutes as f64);
        self
    }

    /// Let a colour picker's user choose translucency (off by default:
    /// docs/color-picker-plan.md §3 rule 3).
    pub fn alpha(self, on: bool) -> Self {
        self.tx.set(self.id, Prop::Alpha, on);
        self
    }

    pub fn format(self, format: crate::fmt::NumberFormat) -> Self {
        self.tx.set(self.id, Prop::Format, format.wire());
        self
    }

    /// A slider's granularity: the thumb rests only on `min + k * step`
    /// (docs/slider-plan.md S1). Must divide the range evenly; 0 is
    /// continuous, the default.
    pub fn step(self, step: f64) -> Self {
        self.tx.set(self.id, Prop::Step, step);
        self
    }

    /// A number field's lower bound (docs/number-field-plan.md §2); never
    /// set, -2^53.
    pub fn min(self, min: f64) -> Self {
        self.tx.set(self.id, Prop::Min, min);
        self
    }

    /// A number field's upper bound; never set, 2^53.
    pub fn max(self, max: f64) -> Self {
        self.tx.set(self.id, Prop::Max, max);
        self
    }

    /// The distance between a slider's drawn ticks, in value units
    /// (docs/slider-plan.md S5): divides the range evenly, a multiple of
    /// the step when one is declared; 0 draws none, the default.
    pub fn tick_spacing(self, spacing: f64) -> Self {
        self.tx.set(self.id, Prop::TickSpacing, spacing);
        self
    }

    /// The least distance between a range's thumbs, in value units
    /// (docs/range-plan.md §2); a multiple of the step when one is declared.
    pub fn min_gap(self, gap: f64) -> Self {
        self.tx.set(self.id, Prop::MinGap, gap);
        self
    }

    /// What a range's low thumb speaks to an assistive reader
    /// (docs/range-plan.md §8 ruling 2); unset, the range's a11y_label.
    pub fn low_label(self, label: impl Into<String>) -> Self {
        self.tx.set(self.id, Prop::LowLabel, label.into());
        self
    }

    pub fn high_label(self, label: impl Into<String>) -> Self {
        self.tx.set(self.id, Prop::HighLabel, label.into());
        self
    }

    /// End the chain: the durable id, releasing the transaction
    /// borrow.
    pub fn id(self) -> WidgetId {
        self.id
    }

    /// End the chain with the BODY's own result — what the closure
    /// returned, so a handle made inside a container reaches the
    /// enclosing scope without an `Option` to smuggle it through.
    pub fn value(self) -> R {
        self.out
    }

    /// End the chain keeping the container body's result too.
    pub fn into_parts(self) -> (WidgetId, R) {
        (self.id, self.out)
    }
}

impl<R> From<Widget<'_, '_, R>> for WidgetId {
    fn from(w: Widget<'_, '_, R>) -> WidgetId {
        w.id
    }
}

/// An open asset: the bytes of one file the app's build put where the
/// running program can find it (docs/assets-plan.md). Read-only
/// structurally, so `tools/check-file-modes.py`'s bug class cannot occur.
pub struct Asset {
    bytes: Arc<[u8]>,
}

impl Asset {
    /// The asset's bytes — a BORROW, the core's own allocation with the
    /// borrow checker keeping it alive. [`Asset::reader`] hands back an
    /// owned one.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The asset as something `std::io::Read` + `Seek`, for a parser that
    /// wants a stream rather than a slice (docs/assets-plan.md).
    pub fn reader(&self) -> std::io::Cursor<Vec<u8>> {
        std::io::Cursor::new(self.bytes.to_vec())
    }

    /// How many bytes the asset has.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Whether the asset has no bytes — which it never does, since the core
    /// refuses a zero-byte asset at the open (assets.rs's wall 2).
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

impl std::ops::Deref for Asset {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

impl std::fmt::Debug for Asset {
    /// The byte count, never the bytes: a `{:?}` that dumped a font would
    /// turn a one-line assertion failure into a hundred-kilobyte diff.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Asset({} bytes)", self.bytes.len())
    }
}

/// What can become a blob on the wire: bytes the app computed, or an
/// [`Asset`] the core read.
pub trait BlobSource {
    /// The bytes this source contributes to the transaction's blob table.
    /// `Arc<[u8]>` because the protocol's `Blob` is crate-private.
    fn blob_bytes(&self) -> Arc<[u8]>;
}

impl BlobSource for [u8] {
    fn blob_bytes(&self) -> Arc<[u8]> {
        Arc::from(self)
    }
}

/// The owned byte spelling, alongside `[u8]`'s (Rust does not chain
/// deref-coercion with unsizing, so `&some_vec` needs its own impl).
impl BlobSource for Vec<u8> {
    fn blob_bytes(&self) -> Arc<[u8]> {
        Arc::from(&self[..])
    }
}

impl BlobSource for Asset {
    fn blob_bytes(&self) -> Arc<[u8]> {
        Arc::clone(&self.bytes)
    }
}

impl From<&Asset> for crate::protocol::Blob {
    fn from(asset: &Asset) -> Self {
        crate::protocol::Blob(Arc::clone(&asset.bytes))
    }
}

/// A transaction under construction. Everything queues locally; commit
/// sends the batch and rings the doorbell once. Dropping a Tx without
/// committing abandons its records and rolls the model back with them.
///
/// `Tx` never leaves the app thread (docs/traps.md, "Tx's !Send guarantee
/// is incidental"):
///
/// ```compile_fail
/// fn assert_send<T: Send>() {}
/// assert_send::<kaya::Tx<'static>>();
/// ```
///
/// ```
/// fn assert_send<T: Send>() {}
/// assert_send::<kaya::SignalId>();
/// assert_send::<kaya::WidgetId>();
/// ```
pub struct Tx<'a> {
    ctx: &'a AppCtx,
    ops: Vec<TxOp>,
    // How to undo this transaction's model edits: a snapshot per
    // touched collection, taken on first touch.
    journal: Vec<(CollectionId, Vec<Instance>)>,
    // Promoted to the app registry at commit, abandoned with an aborted Tx
    // (their signals were never created).
    pending_derived: Vec<(CollectionId, Derived)>,
    // The ambient parent stack: containers push their id around their body,
    // constructors parent to the top, 0 is the template-root sentinel.
    parents: Vec<u64>,
    committed: bool,
}

impl Drop for Tx<'_> {
    fn drop(&mut self) {
        self.ctx.open_transactions.set(self.ctx.open_transactions.get() - 1);
        if !self.committed {
            for op in &self.ops {
                self.ctx.replies.borrow_mut().abandon(op);
            }
            let mut model = self.ctx.model.borrow_mut();
            for (id, snapshot) in self.journal.drain(..).rev() {
                model.insert(id, snapshot);
            }
        }
    }
}

impl<'a> Tx<'a> {
    fn touch(&mut self, collection: CollectionId) {
        if !self.journal.iter().any(|(c, _)| *c == collection) {
            let snapshot = self
                .ctx
                .model
                .borrow()
                .get(&collection)
                .cloned()
                .unwrap_or_default();
            self.journal.push((collection, snapshot));
        }
    }

    fn model_set(
        &mut self,
        collection: CollectionId,
        path: &[Value],
        key: &Value,
        variant: u32,
        record: &[Value],
    ) {
        self.touch(collection);
        let mut model = self.ctx.model.borrow_mut();
        let instances = model.entry(collection).or_default();
        let instance = match instances.iter_mut().position(|i| i.path == path) {
            Some(at) => &mut instances[at],
            None => {
                instances.push(Instance {
                    path: path.to_vec(),
                    entries: Vec::new(),
                });
                instances.last_mut().expect("just pushed")
            }
        };
        match instance.entries.iter_mut().find(|(k, _, _)| k == key) {
            Some((_, v, r)) => {
                *v = variant;
                *r = record.to_vec();
            }
            None => instance.entries.push((key.clone(), variant, record.to_vec())),
        }
    }

    fn model_set_field(
        &mut self,
        collection: CollectionId,
        path: &[Value],
        key: &Value,
        field: u32,
        value: &Value,
    ) {
        self.touch(collection);
        let mut model = self.ctx.model.borrow_mut();
        let record = model
            .get_mut(&collection)
            .and_then(|instances| instances.iter_mut().find(|i| i.path == path))
            .and_then(|i| i.entries.iter_mut().find(|(k, _, _)| k == key))
            .map(|(_, _, record)| record)
            .unwrap_or_else(|| panic!("kaya: update_field of missing key {key:?}"));
        record[field as usize] = value.clone();
    }

    /// Recompute every derived signal rooted at this collection, after each
    /// mutation of the LIVE-ZONE instance: deriveds are declared on root
    /// handles, so nested-instance mutations cannot change their input.
    fn recompute_derived(&mut self, collection: CollectionId) {
        let entries: Vec<(Value, u32, Record)> = self
            .ctx
            .model
            .borrow()
            .get(&collection)
            .and_then(|instances| instances.iter().find(|i| i.path.is_empty()))
            .map(|i| i.entries.clone())
            .unwrap_or_default();
        let mut derived: Vec<Derived> = self
            .ctx
            .derived
            .borrow()
            .get(&collection)
            .cloned()
            .unwrap_or_default();
        derived.extend(
            self.pending_derived
                .iter()
                .filter(|(c, _)| *c == collection)
                .map(|(_, d)| d.clone()),
        );
        for d in derived {
            let value = (d.compute)(&entries);
            self.ops.push(TxOp::WriteSignal { id: d.signal, value });
        }
    }

    fn model_remove(&mut self, collection: CollectionId, path: &[Value], key: &Value) {
        self.touch(collection);
        if let Some(instance) = self
            .ctx
            .model
            .borrow_mut()
            .get_mut(&collection)
            .and_then(|instances| instances.iter_mut().find(|i| i.path == path))
        {
    instance.entries.retain(|(k, _, _)| k != key);
        }
        // The core tears down the copy and every descendant instance in it.
        let mut prefix = path.to_vec();
        prefix.push(key.clone());
        self.purge_children(collection, &prefix);
    }

    fn purge_children(&mut self, collection: CollectionId, prefix: &[Value]) {
        let kids = self
            .ctx
            .children
            .borrow()
            .get(&collection)
            .cloned()
            .unwrap_or_default();
        for kid in kids {
            self.touch(kid);
            if let Some(instances) = self.ctx.model.borrow_mut().get_mut(&kid) {
                instances.retain(|i| {
                    i.path.len() < prefix.len() || i.path[..prefix.len()] != *prefix
                });
            }
            self.purge_children(kid, prefix);
        }
    }

    /// The model: what this guest wrote, exactly.
    ///
    /// The borrow checker is the record-time mirror-read guard:
    ///
    /// ```compile_fail
    /// fn zone_rule(tx: &mut kaya::Tx<'_>, todos: &kaya::Collection<String>) {
    ///     tx.for_each(todos, |_t| {
    ///         tx.len(todos); // cannot borrow `tx`: the body records a blueprint
    ///     });
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// fn zone_rule(tx: &mut kaya::Tx<'_>, todos: &kaya::Collection<String>) {
    ///     for _row in todos.rows(tx) {
    ///         tx.items(todos); // cannot borrow `tx`: the trace is recording
    ///     }
    /// }
    /// ```
    pub fn items<T: KayaSum>(&self, instance: &Collection<T>) -> Vec<(Value, T)> {
        self.ctx
            .model
            .borrow()
            .get(&instance.id)
            .and_then(|instances| instances.iter().find(|i| i.path == instance.path))
            .map(|i| {
                i.entries
                    .iter()
                    .map(|(k, variant, record)| (k.clone(), T::from_parts(*variant, record)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// One row of this instance as the transaction sees it, None for a
    /// missing key.
    pub fn get<T: KayaSum>(&self, instance: &Collection<T>, key: &Value) -> Option<T> {
        self.ctx
            .model
            .borrow()
            .get(&instance.id)
            .and_then(|instances| instances.iter().find(|i| i.path == instance.path))
            .and_then(|i| i.entries.iter().find(|(k, _, _)| k == key))
            .map(|(_, variant, record)| T::from_parts(*variant, record))
    }

    pub fn len<T: KayaSum>(&self, instance: &Collection<T>) -> usize {
        self.ctx
            .model
            .borrow()
            .get(&instance.id)
            .and_then(|instances| instances.iter().find(|i| i.path == instance.path))
            .map(|i| i.entries.len())
            .unwrap_or(0)
    }

    /// Make this transaction one undoable step, under `label`
    /// (docs/undo-plan.md D2, D8).
    pub fn undoable(&mut self, label: impl Into<String>) {
        self.undoable_in(crate::protocol::DEFAULT_WINDOW, label);
    }

    /// [`Tx::undoable`] against an auxiliary window's ledger: each window
    /// has its own history.
    pub fn undoable_in(&mut self, window: WindowId, label: impl Into<String>) {
        assert!(
            !self
                .ops
                .iter()
                .any(|op| matches!(op, TxOp::UndoGroup { .. })),
            "kaya: this transaction is already an undo group — one name per step"
        );
        self.ops.insert(
            0,
            TxOp::UndoGroup {
                window,
                label: label.into(),
            },
        );
    }

    pub fn signal(&mut self, initial: impl Into<Value>) -> SignalId {
        let id = self.ctx.alloc_signal();
        self.ops.push(TxOp::CreateSignal {
            id,
            initial: initial.into(),
        });
        id
    }

    pub fn write(&mut self, signal: SignalId, value: impl Into<Value>) {
        self.ops.push(TxOp::WriteSignal {
            id: signal,
            value: value.into(),
        });
    }

    pub fn widget(&mut self, kind: WidgetKind) -> WidgetId {
        let id = self.ctx.alloc_widget();
        self.ops.push(TxOp::CreateWidget { id, kind });
        self.auto_parent(id.0);
        id
    }

    /// The current ambient parent (0 when the scope roots itself:
    /// template bodies, or no open container).
    fn current_parent(&self) -> u64 {
        self.parents.last().copied().unwrap_or(0)
    }

    /// THE CONTAINER THIS BODY IS DECLARING INTO — how a container's own
    /// handle reaches its body in the chain family, where the closure
    /// takes the transaction rather than the handle. Every declaration
    /// inside the body already parents through this same ambient stack.
    pub fn container(&self) -> WidgetId {
        let p = self.current_parent();
        assert!(
            p != 0,
            "kaya: container() outside any container body — call it inside a \
             column/row/scroll/grid/labeled body, whose handle it answers"
        );
        WidgetId(p)
    }

    fn auto_parent(&mut self, id: u64) {
        let p = self.current_parent();
        if p != 0 {
            self.ops.push(TxOp::AddChild {
                parent: WidgetId(p),
                child: WidgetId(id),
            });
        }
    }

    pub fn set(&mut self, widget: WidgetId, prop: Prop, value: impl Into<Value>) {
        let value = value.into();
        // A widget made rich after its text seeds the mirror with that text,
        // as the core's does.
        let seed = match (prop, &value) {
            (Prop::Rich, Value::Bool(true)) => self.ops.iter().rev().find_map(|op| match op {
                TxOp::SetProperty { widget: w, prop: Prop::Text, value: PropValue::Const(Value::Str(text)) }
                    if *w == widget =>
                {
                    Some(text.as_str())
                }
                _ => None,
            }),
            _ => None,
        };
        self.ctx.mirror_write(widget.0, prop, &value, seed.unwrap_or(""));
        self.ops.push(TxOp::SetProperty {
            widget,
            prop,
            value: PropValue::Const(value),
        });
    }

    /// Set a primary-surface property ([`WindowProp`]; window 0 —
    /// auxiliary windows are not in the vocabulary yet). The floor
    /// the sugar below rides.
    pub fn set_window(&mut self, prop: WindowProp, value: impl Into<Value>) {
        self.ops.push(TxOp::SetWindowProp {
            window: DEFAULT_WINDOW,
            prop,
            value: PropValue::Const(value.into()),
        });
    }

    /// Create an auxiliary window (capability-gated: a phone host rejects
    /// it at the root). Materializes hidden; mounting a root presents it.
    /// Returns a proxy for its props:
    /// `tx.create_window(WindowId(1)).title("inspector").size(480.0, 320.0)`.
    pub fn create_window(&mut self, window: WindowId) -> WindowRef<'_, 'a> {
        self.ops.push(TxOp::CreateWindow { window });
        WindowRef { tx: self, window, dock_player: None }
    }

    /// Request the app's brand accent: one hex is the whole call
    /// (docs/styling-plan.md D1/D2).
    pub fn brand_accent(&mut self, seed: u32) {
        self.ops.push(TxOp::SetBrandAccent { seed, light: None, dark: None });
    }

    /// The per-appearance form: `seed` fills whatever `light`/`dark`
    /// leave unstated (D1's grammar).
    pub fn brand_accent_with(&mut self, seed: u32, light: Option<u32>, dark: Option<u32>) {
        self.ops.push(TxOp::SetBrandAccent { seed, light, dark });
    }

    /// Open an [`Asset`] — a file the app's own build shipped beside it. A
    /// miss panics with [`crate::assets::asset_why_not`]'s sentence.
    pub fn asset(&self, name: &str) -> Asset {
        match crate::assets::read(name) {
            Ok(bytes) => Asset { bytes: Arc::from(bytes) },
            // Unwrapped and unprefixed: anything added here would be a
            // second author for the sentence.
            Err(sentence) => panic!("{sentence}"),
        }
    }

    /// Why [`Tx::asset`] would fail for this name, without raising; `""`
    /// means it resolves (docs/deferred.md, the assets entry).
    pub fn asset_miss_sentence(&self, name: &str) -> String {
        crate::assets::asset_why_not(name)
    }

    /// Request the app's brand typeface: the family, never the scale
    /// (docs/styling-plan.md Slice 2b).
    pub fn brand_typeface(&mut self, family: &str) {
        self.ops.push(TxOp::SetBrandTypeface(TypefaceRequest {
            family: family.to_string(),
            platforms: Vec::new(),
            font: None,
        }));
    }

    /// The per-platform form, plus the font-file form: `family` is the
    /// default and `platforms` overrides it, while `font` ships a font file.
    ///
    /// `font` is a [`BlobSource`], so both spellings fit:
    ///
    /// ```ignore
    /// let font = tx.asset("fonts/sora-wght.ttf");
    /// tx.brand_typeface_with("Sora", &[], Some(&font));   // no copy
    /// tx.brand_typeface_with("Sora", &[], Some(&my_vec)); // one copy
    /// ```
    pub fn brand_typeface_with(
        &mut self,
        family: &str,
        platforms: &[(Platform, &str)],
        font: Option<&dyn BlobSource>,
    ) {
        self.ops.push(TxOp::SetBrandTypeface(TypefaceRequest {
            family: family.to_string(),
            platforms: platforms
                .iter()
                .map(|(tag, f)| (*tag as u32, (*f).to_string()))
                .collect(),
            font: font.map(|source| crate::protocol::Blob(source.blob_bytes())),
        }));
    }

    /// Register a font file the app ships, so a `family` prop naming its
    /// family resolves on every platform (docs/looks-plan.md §3.7):
    /// `tx.register_typeface(&tx.asset("fonts/jetbrains-mono-wght.ttf"))`.
    pub fn register_typeface(&mut self, font: &dyn BlobSource) {
        self.ops.push(TxOp::RegisterTypeface(crate::protocol::Blob(font.blob_bytes())));
    }

    /// Declare the app's identity (docs/app-identity-plan.md,
    /// docs/tasks-s3-plan.md N4): no arguments, reads the asset root's own
    /// `identity.toml`.
    pub fn app_identity(&mut self) {
        self.ops.push(TxOp::SetAppIdentity(crate::protocol::AppIdentity {
            name: String::new(),
            icon: None,
        }));
    }

    pub fn window(&mut self, window: WindowId) -> WindowRef<'_, 'a> {
        WindowRef { tx: self, window, dock_player: None }
    }

    /// Close and forget an auxiliary window. Also the veto grammar's
    /// confirmation: answer a close_requested with this, and the
    /// reconciliation after a window_closed.
    pub fn destroy_window(&mut self, window: WindowId) {
        self.ops.push(TxOp::DestroyWindow { window });
    }

    /// Push a navigation entry onto the primary surface's stack (entry ids
    /// are guest-allocated in the shared surface namespace). Materializes
    /// covered/incoming; mounting a root into it presents it:
    /// `let e = tx.push_entry(WindowId(7)).title("detail").id();`
    pub fn push_entry(&mut self, entry: WindowId) -> EntryRef<'_, 'a> {
        self.push_entry_in(DEFAULT_WINDOW, entry)
    }

    /// Push onto another window's stack (the System Settings shape:
    /// a stack inside a desktop auxiliary).
    pub fn push_entry_in(&mut self, window: WindowId, entry: WindowId) -> EntryRef<'_, 'a> {
        self.ops.push(TxOp::PushEntry { window, entry });
        EntryRef { tx: self, entry }
    }

    /// Pop the primary stack's top entry and forget its tree. Also
    /// the back-veto grammar's confirmation: answer a back_requested
    /// with this. Popping an empty stack is a scene error.
    pub fn pop_entry(&mut self) {
        self.pop_entry_in(DEFAULT_WINDOW);
    }

    pub fn pop_entry_in(&mut self, window: WindowId) {
        self.ops.push(TxOp::PopEntry { window });
    }

    /// Set a navigation-entry property to a constant ([`EntryProp`];
    /// the floor the [`EntryRef`] chain rides).
    pub fn set_entry_prop(&mut self, entry: WindowId, prop: EntryProp, value: impl Into<Value>) {
        self.ops.push(TxOp::SetEntryProp {
            entry,
            prop,
            value: PropValue::Const(value.into()),
        });
    }

    /// Request a sheet over the primary window (docs/sheet-plan.md): a
    /// modal hosting a root, presented by `mount_in`:
    /// `let s = tx.present_sheet(WindowId(11)).title("new task").id();`
    pub fn present_sheet(&mut self, sheet: WindowId) -> SheetRef<'_, 'a> {
        self.present_sheet_over(DEFAULT_WINDOW, sheet)
    }

    /// Request a sheet over another window or over a LIVE SHEET (the
    /// chain: one child per parent, a second refused at the root).
    pub fn present_sheet_over(&mut self, parent: WindowId, sheet: WindowId) -> SheetRef<'_, 'a> {
        self.ops.push(TxOp::PresentSheet { parent, sheet });
        SheetRef { tx: self, sheet }
    }

    /// Dismiss a live sheet and forget its tree, child sheets with it;
    /// also the dismiss-veto grammar's confirmation (answer a
    /// dismiss_requested with this).
    pub fn dismiss_sheet(&mut self, sheet: WindowId) {
        self.ops.push(TxOp::DismissSheet { sheet });
    }

    /// Set a sheet property to a constant ([`SheetProp`]; the floor the
    /// [`SheetRef`] chain rides).
    pub fn set_sheet_prop(&mut self, sheet: WindowId, prop: SheetProp, value: impl Into<Value>) {
        self.ops.push(TxOp::SetSheetProp {
            sheet,
            prop,
            value: PropValue::Const(value.into()),
        });
    }

    /// Add a document to the primary window (docs/doctabs-plan.md §2): a
    /// surface `mount_in` fills, appended to the active strip. The first
    /// document added becomes the active one; any other waits for
    /// [`DocumentRef::select`] or [`Tx::select_document`].
    pub fn add_document(&mut self, document: WindowId) -> DocumentRef<'_, 'a> {
        self.add_document_in(DEFAULT_WINDOW, document)
    }

    /// Add a document to another window.
    pub fn add_document_in(&mut self, window: WindowId, document: WindowId) -> DocumentRef<'_, 'a> {
        self.ops.push(TxOp::AddDocument { window, document });
        DocumentRef { tx: self, document }
    }

    /// The prop chain of a document already added.
    pub fn document(&mut self, document: WindowId) -> DocumentRef<'_, 'a> {
        DocumentRef { tx: self, document }
    }

    /// Make a document the active one: configuration, never echoes
    /// document_selected.
    pub fn select_document(&mut self, document: WindowId) {
        self.ops.push(TxOp::SelectDocument { document });
    }

    /// Close a document and forget its tree; also the answer that agrees to
    /// a close request. Never echoes document_closed. A window left with no
    /// documents closes (a phone shows its empty state).
    pub fn close_document(&mut self, document: WindowId) {
        self.ops.push(TxOp::CloseDocument { document });
    }

    /// Set a document property to a constant ([`DocumentProp`]; the floor
    /// [`DocumentRef`] rides).
    pub fn set_document_prop(&mut self, document: WindowId, prop: DocumentProp, value: impl Into<Value>) {
        self.ops.push(TxOp::SetDocumentProp {
            document,
            prop,
            value: PropValue::Const(value.into()),
        });
    }

    /// A document property driven by a signal.
    pub fn bind_document_prop(&mut self, document: WindowId, prop: DocumentProp, signal: SignalId) {
        self.ops.push(TxOp::SetDocumentProp {
            document,
            prop,
            value: PropValue::Signal(signal),
        });
    }

    /// Declare a shared region of the primary window at `edge`
    /// (docs/doctabs-plan.md §1.7): a surface every document shares, filled
    /// by `mount_in`. The window must already hold a document.
    pub fn add_region(&mut self, region: WindowId, edge: RegionEdge) -> WindowId {
        self.add_region_in(DEFAULT_WINDOW, region, edge)
    }

    pub fn add_region_in(&mut self, window: WindowId, region: WindowId, edge: RegionEdge) -> WindowId {
        self.ops.push(TxOp::AddRegion { window, region, edge });
        region
    }

    /// Append a section to the primary surface's section set (ids are
    /// guest-allocated in the shared surface namespace). The first added
    /// becomes selected; the set is append-only. Mounting a root into it
    /// fills its pane.
    pub fn add_section(&mut self, section: WindowId) -> SectionRef<'_, 'a> {
        self.add_section_in(DEFAULT_WINDOW, section)
    }

    /// Append onto another window's section set.
    pub fn add_section_in(&mut self, window: WindowId, section: WindowId) -> SectionRef<'_, 'a> {
        self.ops.push(TxOp::AddSection { window, section });
        SectionRef { tx: self, section }
    }

    /// Select a section programmatically: configuration, never echoes
    /// section_selected (the echo doctrine).
    pub fn select_section(&mut self, section: WindowId) {
        self.select_section_in(DEFAULT_WINDOW, section);
    }

    pub fn select_section_in(&mut self, window: WindowId, section: WindowId) {
        self.ops.push(TxOp::SelectSection { window, section });
    }

    /// Set a section property to a constant ([`SectionProp`]; the
    /// floor the [`SectionRef`] chain rides).
    pub fn set_section_prop(
        &mut self,
        section: WindowId,
        prop: SectionProp,
        value: impl Into<Value>,
    ) {
        self.ops.push(TxOp::SetSectionProp {
            section,
            prop,
            value: PropValue::Const(value.into()),
        });
    }

    /// A section property driven by a signal (the widget `bind` rule).
    pub fn bind_section_prop(&mut self, section: WindowId, prop: SectionProp, signal: SignalId) {
        self.ops.push(TxOp::SetSectionProp {
            section,
            prop,
            value: PropValue::Signal(signal),
        });
    }

    /// Request a modal alert (the request/result grammar): a chain ending in
    /// [`AlertRef::show`], which sends the one atomic record and returns the
    /// request's id. The handler binds to the REQUEST, never to the app. Up
    /// to two actions (the platform floor); the cancel label is required and
    /// explicit, the slot every native dismissal resolves to. One alert may
    /// be live per process.
    /// Post a local notification with a guest-chosen id (docs/tasks-s3-plan.md
    /// N1): chain `.title()`, `.body()`, `.at()` and `.show()`.
    pub fn show_notification(&mut self, notification: u64) -> NotificationRef<'_, 'a> {
        NotificationRef {
            tx: self,
            spec: crate::protocol::NotificationSpec {
                notification: crate::protocol::NotificationId(notification),
                at: 0,
                title: String::new(),
                body: String::new(),
                reply: String::new(),
            },
        }
    }

    /// Withdraw a pending or delivered notification (a reminder that was
    /// cleared). An unknown id is ignored by the platform.
    pub fn cancel_notification(&mut self, notification: crate::protocol::NotificationId) {
        self.ops.push(TxOp::CancelNotification(notification));
    }

    /// Show a toast in the primary window (docs/toast-plan.md): a short
    /// message that goes by itself, at most one action. Chain `.action()`,
    /// `.undo()`, `.long()`, `.in_window()` and `.show()`, whose id
    /// [`Messages::on_toast`] binds the one answer to. A second toast in the
    /// same window replaces this one, which answers `Closed`.
    pub fn show_toast(&mut self, text: &str) -> ToastRef<'_, 'a> {
        let toast = self.ctx.alloc_toast();
        ToastRef {
            tx: self,
            spec: crate::protocol::ToastSpec {
                window: DEFAULT_WINDOW,
                toast,
                duration: crate::protocol::ToastDuration::Short,
                action: crate::protocol::ToastAction::None,
                text: text.to_owned(),
                action_label: String::new(),
            },
        }
    }

    /// Withdraw a shown toast. It answers nothing: the app caused it.
    pub fn dismiss_toast(&mut self, toast: crate::protocol::ToastId) {
        self.ops.push(TxOp::DismissToast(toast));
    }

    pub fn show_alert(&mut self) -> AlertRef<'_, 'a> {
        let alert = self.ctx.alloc_alert();
        AlertRef {
            tx: self,
            spec: AlertSpec {
                window: DEFAULT_WINDOW,
                alert,
                title: String::new(),
                message: String::new(),
                actions: Vec::new(),
                cancel: String::new(),
            },
        }
    }

    /// Ask the platform for files. THE PICK, not the open — the result
    /// carries handles you redeem later (DESIGN.md, File dialogs). One
    /// dialog may be live per process; show the next from the first's
    /// result handler. Cancel arrives as an EMPTY list.
    pub fn pick_files(&mut self) -> FileDialogRef<'_, 'a> {
        let dialog = self.ctx.alloc_file_dialog();
        FileDialogRef {
            tx: self,
            spec: crate::protocol::FileDialogSpec {
                window: DEFAULT_WINDOW,
                dialog,
                multiple: true,
                content: crate::protocol::FileContent::Any,
                filters: Vec::new(),
            },
        }
    }

    /// Put one clip on the system clipboard, offered in as many
    /// representations as the app fills in. kaya DERIVES NOTHING between
    /// them — that is a rendering decision the app owns — except a file
    /// list, which also gets the platform's text rendition.
    pub fn copy(&mut self) -> CopyRef<'_, 'a> {
        CopyRef { tx: self, clip: crate::protocol::Clip::default() }
    }

    /// Read the clipboard OUTSIDE any paste gesture — the privileged one.
    /// The platforms have deliberately made it expensive: iOS prompts for
    /// another app's content, Android answers nothing without focus,
    /// Wayland delivers no offer to an unfocused client. Reach for it when
    /// there IS no paste, not to implement Paste.
    pub fn read_clipboard(&mut self) -> ClipReadRef<'_, 'a> {
        let request = self.ctx.alloc_clip_read();
        ClipReadRef { tx: self, request, accepting: Vec::new() }
    }

    /// The single-file spelling. The floor always returns a LIST; this only
    /// asks the platform for one, so the result carries zero or one file.
    pub fn pick_file(&mut self) -> FileDialogRef<'_, 'a> {
        let mut r = self.pick_files();
        r.spec.multiple = false;
        r
    }

    /// Ask the platform where to save; [`Messages::on_saved`] binds the
    /// handler and cancel arrives as `None`. The handle opens empty
    /// (docs/save-plan.md D1).
    pub fn save_file(&mut self, suggested_name: impl Into<String>) -> SaveDialogRef<'_, 'a> {
        let dialog = self.ctx.alloc_file_dialog();
        SaveDialogRef {
            tx: self,
            spec: crate::protocol::SaveDialogSpec {
                window: DEFAULT_WINDOW,
                dialog,
                suggested_name: suggested_name.into(),
                filters: Vec::new(),
            },
        }
    }

    /// Set a property on any window ([`set_window`] targets the
    /// primary).
    pub fn set_window_prop(&mut self, window: WindowId, prop: WindowProp, value: impl Into<Value>) {
        self.ops.push(TxOp::SetWindowProp {
            window,
            prop,
            value: PropValue::Const(value.into()),
        });
    }

    pub fn bind(&mut self, widget: WidgetId, prop: Prop, signal: SignalId) {
        self.ops.push(TxOp::SetProperty {
            widget,
            prop,
            value: PropValue::Signal(signal),
        });
    }

    pub fn add_child(&mut self, parent: WidgetId, child: WidgetId) {
        self.ops.push(TxOp::AddChild { parent, child });
    }

    /// A child's flex-grow weight within its enclosing row/column: 0 (the
    /// default) is natural size. Kind-agnostic. See [`Prop::Grow`] for the
    /// full contract.
    pub fn grow(&mut self, widget: WidgetId, weight: f64) {
        self.set(widget, Prop::Grow, weight);
    }

    /// A container's inter-child gap on its main axis, in DIP (default 8).
    /// Containers only. See [`Prop::Spacing`].
    pub fn spacing(&mut self, widget: WidgetId, gap: f64) {
        self.set(widget, Prop::Spacing, gap);
    }

    /// A container's own padding: one value for all four sides, or the
    /// pair `(vertical, horizontal)` (docs/styling-plan.md D3). Containers
    /// only. See [`Prop::Inset`] and [`Prop::InsetX`].
    pub fn inset(&mut self, widget: WidgetId, pad: impl Into<Inset>) {
        let pad = pad.into();
        self.set(widget, Prop::Inset, pad.vertical);
        if let Some(sides) = pad.horizontal {
            self.set(widget, Prop::InsetX, sides);
        }
    }

    /// A container's cross-axis child placement (the normalized
    /// default is [`Align::Start`]). Containers only; baseline is
    /// rows-only. See [`Prop::Align`].
    pub fn align(&mut self, widget: WidgetId, align: Align) {
        self.set(widget, Prop::Align, align.wire());
    }

    /// A textarea ONE LINE TALL AT REST that grows with its text to `lines`
    /// lines, then scrolls inside itself (docs/grow-lines-plan.md).
    pub fn max_lines(&mut self, widget: WidgetId, lines: u32) {
        self.set(widget, Prop::MaxLines, f64::from(lines));
    }

    /// A textarea that numbers its logical lines in a gutter beside the text,
    /// a wrapped line's continuation unnumbered (docs/code-surface-plan.md G1).
    pub fn line_numbers(&mut self, widget: WidgetId, on: bool) {
        self.set(widget, Prop::LineNumbers, on);
    }

    /// A label, entry or textarea in the platform's own monospaced face, the
    /// family and never the size (docs/code-surface-plan.md M1).
    pub fn monospaced(&mut self, widget: WidgetId, on: bool) {
        self.set(widget, Prop::Monospaced, on);
    }

    /// A label, entry or textarea at `scale` times the size the platform
    /// gives it, so it follows the user's text-size setting: an editor's
    /// zoom (docs/code-surface-plan.md S1). 0.5 to 3; 1 is the platform's.
    pub fn text_scale(&mut self, widget: WidgetId, scale: impl Into<LiveSource<F64Kind>>) {
        self.set_live(widget, Prop::TextScale, scale.into());
    }

    /// Ask for the installed font families, answered once by
    /// [`Messages::on_font_families`] (docs/code-surface-plan.md M3).
    pub fn list_font_families(&mut self) {
        self.ops.push(TxOp::ListFontFamilies);
    }

    /// Ask for one installed family's faces, answered once by
    /// [`Messages::on_font_faces`] (docs/font-picker-plan.md §4.4).
    pub fn list_font_faces(&mut self, family: impl Into<String>) {
        self.ops.push(TxOp::ListFontFaces { family: family.into() });
    }

    /// A label, entry or textarea at a face weight, the OpenType class 1 to
    /// 1000 (400 regular, 700 bold), on whatever family it resolves to; a
    /// weight the family lacks is matched to its nearest face and a missing
    /// bold synthesized (docs/font-picker-plan.md §2.3, §2.4).
    pub fn font_weight(&mut self, widget: WidgetId, weight: u16) {
        self.set(widget, Prop::FontWeight, f64::from(weight));
    }

    /// A label, entry or textarea slanted: the family's italic or oblique
    /// face, synthesized where it has none (docs/font-picker-plan.md §2.3).
    pub fn font_italic(&mut self, widget: WidgetId, on: bool) {
        self.set(widget, Prop::FontItalic, on);
    }

    /// A label, entry or textarea at a face width, the OpenType class 1 to 9
    /// (5 normal), matched to the family's nearest (docs/font-picker-plan.md §2.3).
    pub fn font_width(&mut self, widget: WidgetId, width: u8) {
        self.set(widget, Prop::FontWidth, f64::from(width));
    }

    /// Ask the platform's font picker for a family and, with
    /// [`FontDialogRef::faces`], a face; [`Messages::on_font_chosen`] binds
    /// the handler and cancel arrives as `None`. Nothing is applied by kaya
    /// (docs/font-picker-plan.md §4).
    pub fn choose_font(&mut self) -> FontDialogRef<'_, 'a> {
        let dialog = self.ctx.alloc_file_dialog();
        FontDialogRef {
            tx: self,
            spec: crate::protocol::FontDialogSpec {
                window: DEFAULT_WINDOW,
                dialog,
                code_only: false,
                faces: false,
                family: String::new(),
                weight: 0,
                italic: false,
                width: 0,
            },
        }
    }

    /// A label, entry or textarea in an INSTALLED family by name, the user's
    /// pick from [`Messages::on_font_families`]'s list; a family the
    /// platform does not have falls back to the role (`monospaced`, else the
    /// platform's own face). Empty unsets it (docs/code-surface-plan.md M2).
    pub fn family(&mut self, widget: WidgetId, name: impl Into<LiveSource<StrKind>>) {
        self.set_live(widget, Prop::Family, name.into());
    }

    /// A scroll that FOLLOWS ITS END: while the viewport shows the end of its
    /// content, growth keeps the end in view; once the user scrolls away,
    /// growth leaves the view where it is (docs/follow-end-plan.md).
    pub fn follows_end(&mut self, widget: WidgetId, on: bool) {
        self.set(widget, Prop::FollowsEnd, on);
    }

    /// A row or column FILLED with a platform tint: kaya chooses the fill,
    /// the corner radius, the inset (unless [`Tx::inset`] set one) and the
    /// foreground of what sits inside (docs/tints-plan.md T2).
    pub fn filled(&mut self, widget: WidgetId, tint: Tint) {
        self.set(widget, Prop::Filled, tint.wire());
    }

    /// A row or column's ground fading from `color`, clamped by the core for
    /// the appearance's text, into the platform's window ground
    /// (docs/styling-pass-plan.md Y2). [`crate::image_dominant`] is the
    /// usual colour.
    pub fn ground_gradient(&mut self, widget: WidgetId, color: impl Into<LiveSource<ColorKind>>) {
        self.set(widget, Prop::Ground, crate::wire::GROUND_GRADIENT);
        self.set_live(widget, Prop::Color, color.into());
    }

    /// A row or column filled with the app's own colour (docs/looks-plan.md
    /// §3.2): `filled color` and the `color` prop in one act.
    pub fn filled_color(&mut self, widget: WidgetId, color: impl Into<LiveSource<ColorKind>>) {
        self.set(widget, Prop::Filled, i64::from(crate::wire::TINT_COLOR));
        self.set_live(widget, Prop::Color, color.into());
    }

    /// A row or column covered by a picture (docs/styling-pass-plan.md Y3);
    /// text over it sits inside a container filled with [`Tint::Overlay`].
    pub fn ground_image(&mut self, widget: WidgetId, bytes: impl Into<LiveSource<BlobKind>>) {
        self.set(widget, Prop::Ground, crate::wire::GROUND_IMAGE);
        self.set_live(widget, Prop::Source, bytes.into());
    }

    /// An image's clip (docs/styling-pass-plan.md Y6).
    pub fn shape(&mut self, widget: WidgetId, shape: Shape) {
        self.set(widget, Prop::Shape, shape.wire());
    }

    /// Where an overlay sits in its layers container's box (docs/layering-plan.md LY3).
    pub fn place(&mut self, widget: WidgetId, place: Place) {
        self.set(widget, Prop::Place, place.wire());
    }

    /// A label in a tint's standalone colour (docs/styling-pass-plan.md Y7).
    pub fn tint(&mut self, widget: WidgetId, tint: impl Into<LiveSource<TintKind>>) {
        self.set_live(widget, Prop::Tint, tint.into());
    }

    /// An activatable container's selected surface: the app's state, written
    /// where it wants it (docs/styling-pass-plan.md Y4).
    pub fn selected(&mut self, widget: WidgetId, on: impl Into<LiveSource<BoolKind>>) {
        self.set_live(widget, Prop::Selected, on.into());
    }

    /// A widget not drawn and taking no space, its state kept: `When`
    /// controls existence, `hidden` controls space (DESIGN.md, Structural
    /// operators).
    pub fn hidden(&mut self, widget: WidgetId, on: impl Into<LiveSource<BoolKind>>) {
        self.set_live(widget, Prop::Hidden, on.into());
    }

    /// An image's widest in points: the picture scales down to fit, its
    /// shape kept, and never up (docs/photo-attach-plan.md §2).
    pub fn max_width(&mut self, widget: WidgetId, points: f64) {
        self.set(widget, Prop::MaxWidth, points);
    }

    /// An image's tallest in points, [`Tx::max_width`]'s twin.
    pub fn max_height(&mut self, widget: WidgetId, points: f64) {
        self.set(widget, Prop::MaxHeight, points);
    }

    /// What an image is waiting for: `Loading` draws the loading look until
    /// bytes arrive and keeps an earlier picture while it waits, `Failed`
    /// the failed look. A busy image declares its box with `fit` and both
    /// bounds (docs/network-images-plan.md N2, N3).
    pub fn phase(&mut self, widget: WidgetId, phase: impl Into<LiveSource<ImagePhaseKind>>) {
        self.set_live(widget, Prop::Phase, phase.into());
    }

    /// A live image's bytes, replaced or bound to a signal of bytes.
    pub fn image_source(&mut self, widget: WidgetId, bytes: impl Into<LiveSource<BlobKind>>) {
        self.set_live(widget, Prop::Source, bytes.into());
    }

    /// A container's arrangement axis (the creation kind's own is the
    /// default), or the direction a scroll scrolls (vertical unless set;
    /// docs/hscroll-plan.md). Containers and scrolls only, and the widget
    /// stays addressable by its CREATION kind whatever the axis says today.
    /// See [`Prop::Axis`].
    pub fn axis(&mut self, widget: WidgetId, axis: Axis) {
        self.set(widget, Prop::Axis, axis.wire());
    }

    /// A DECLARED BREAKPOINT on the primary window
    /// (docs/adaptive-layout-plan.md D3): while the window's size class is
    /// `when` the setters recorded by `build` apply, and leaving it they
    /// auto-revert. THE CORE evaluates — iOS reports the platform's own
    /// class, every other platform derives it from the width at the
    /// kaya-owned 600-point boundary.
    pub fn breakpoint_when(
        &mut self,
        when: SizeClass,
        build: impl FnOnce(&mut BreakpointSetters),
    ) {
        let mut setters = BreakpointSetters { setters: Vec::new() };
        build(&mut setters);
        self.ops.push(TxOp::CreateBreakpoint {
            window: crate::protocol::DEFAULT_WINDOW,
            when: when.wire(),
            setters: setters.setters,
        });
    }

    /// This widget's accessibility IDENTIFIER: a stable authored key,
    /// NEVER spoken. Universal — every kind carries one. See
    /// [`Prop::A11yId`].
    pub fn a11y_id(&mut self, widget: WidgetId, id: impl Into<LiveSource<StrKind>>) {
        self.set_live(widget, Prop::A11yId, id.into());
    }

    /// One live Str source onto one prop: a constant sets, a signal binds.
    fn set_live<K>(&mut self, widget: WidgetId, prop: Prop, src: LiveSource<K>) {
        match src.inner {
            LiveInner::Const(value) => self.set(widget, prop, value),
            LiveInner::Signal(signal) => self.bind(widget, prop, signal),
        }
    }

    /// What this widget accepts from a paste: the closed kinds by name
    /// (`text`, `html`, `image`, `files`) and any custom format ids, space
    /// separated.
    pub fn accepts(&mut self, widget: WidgetId, list: &str) {
        self.set(widget, Prop::Accepts, list);
    }

    /// Declare what this widget hands over when dragged: a clip chain in
    /// the copy chain's shape plus the operations it allows
    /// (docs/dnd-plan.md D1). An empty chain withdraws the declaration.
    pub fn draggable(&mut self, widget: WidgetId) -> DragRef<'_, 'a> {
        DragRef {
            tx: self,
            widget,
            clip: crate::protocol::Clip::default(),
            operations: 0,
            path: Vec::new(),
        }
    }

    /// ONE stamped copy's drag declaration (docs/dnd-plan.md §4): the
    /// template node and the copy's keys, outermost first, name it — the
    /// per-row payload an app declares after the row's insert. It
    /// overrides the template's own declaration for that copy and follows
    /// the copy through a re-stamp.
    pub fn draggable_at(&mut self, node: TemplateNodeId, path: &Path) -> DragRef<'_, 'a> {
        DragRef {
            tx: self,
            widget: WidgetId(node.0),
            clip: crate::protocol::Clip::default(),
            operations: 0,
            path: path.clone(),
        }
    }

    /// ONE stamped copy's drop declaration, `draggable_at`'s twin; the
    /// copy's accept list is the template's `accepts`.
    pub fn drop_target_at(&mut self, node: TemplateNodeId, path: &Path, ops: &[Op]) {
        self.ops.push(TxOp::SetDropTarget {
            widget: WidgetId(node.0),
            operations: ops.iter().fold(0, |m, op| m | op.mask()),
            path: path.clone(),
        });
    }

    /// Declare that this widget receives drops, performing these
    /// operations; what it TAKES is its accept list ([`Tx::accepts`]),
    /// which must be declared first. Empty withdraws it.
    pub fn drop_target(&mut self, widget: WidgetId, ops: &[Op]) {
        let operations = ops.iter().fold(0, |m, op| m | op.mask());
        self.ops.push(TxOp::SetDropTarget { widget, operations, path: Vec::new() });
    }

    /// Rows of this live For drag within their own collection
    /// (docs/dnd-plan.md D8); the drop reports the anchor row and the app
    /// confirms with a move.
    pub fn reorderable(&mut self, container: WidgetId, enabled: bool) {
        self.ops.push(TxOp::SetReorderable { container, enabled: u32::from(enabled) });
    }

    /// This widget's accessibility LABEL: what an assistive client speaks
    /// for it, separate from [`Tx::a11y_id`]. Unset keeps whatever the
    /// platform derives from the control's own content; setting it
    /// OVERRIDES that.
    pub fn help(&mut self, widget: WidgetId, text: impl Into<LiveSource<StrKind>>) {
        self.set_live(widget, Prop::Help, text.into());
    }

    /// The prompt an empty text field shows (docs/search-plan.md S3): the
    /// platform's own placeholder, never the text, never emitted.
    pub fn placeholder(&mut self, widget: WidgetId, text: impl Into<LiveSource<StrKind>>) {
        self.set_live(widget, Prop::Placeholder, text.into());
    }

    /// What an entry or secure field holds, so the platform's password
    /// manager, one-time-code autofill and keyboard can act on it
    /// (docs/autofill-plan.md A1-A3). `ContentType::None` takes the hint away.
    pub fn content_type(&mut self, widget: WidgetId, content: crate::protocol::ContentType) {
        self.set(widget, Prop::ContentType, content.wire());
    }

    /// An expander's second header line (docs/expander-plan.md K3); empty
    /// draws none.
    pub fn summary(&mut self, widget: WidgetId, text: impl Into<LiveSource<StrKind>>) {
        self.set_live(widget, Prop::Summary, text.into());
    }

    /// Whether an expander's body shows (docs/expander-plan.md K4). A write
    /// never echoes; the user's own activation of the header reaches
    /// [`Messages::on_toggle`] with the new state.
    pub fn expanded(&mut self, widget: WidgetId, on: impl Into<LiveSource<BoolKind>>) {
        self.set_live(widget, Prop::Expanded, on.into());
    }

    /// Whether a secure field shows its text (docs/reveal-plan.md V1). A
    /// write never echoes; the user's own toggle reaches
    /// [`Messages::on_toggle`] with the new state.
    pub fn revealed(&mut self, widget: WidgetId, on: bool) {
        self.set(widget, Prop::Revealed, on);
    }

    /// A secure field carries the platform's own show/hide toggle
    /// (docs/reveal-plan.md V1); each flip reaches [`Messages::on_toggle`].
    pub fn revealable(&mut self, widget: WidgetId) {
        self.set(widget, Prop::Revealable, true);
    }

    /// An image, video view or canvas extends past the window's inset and the
    /// safe area to the window's edge on each side it touches, never under the
    /// keyboard (docs/safe-area-plan.md A3). Live zone only (A16).
    pub fn bleed(&mut self, widget: WidgetId) {
        self.set(widget, Prop::Bleed, true);
    }

    /// A `role link` label's destination (docs/tasks-s2-plan.md T3).
    pub fn href(&mut self, widget: WidgetId, url: impl Into<LiveSource<StrKind>>) {
        self.set_live(widget, Prop::Href, url.into());
    }

    /// Cross-axis stretch for one child (docs/layout-knobs-plan.md §1).
    pub fn fill(&mut self, widget: WidgetId, on: bool) {
        self.set(widget, Prop::Fill, on);
    }

    /// Auto columns at a floor (docs/layout-knobs-plan.md §3).
    pub fn number_format(&mut self, widget: WidgetId, format: crate::fmt::NumberFormat) {
        self.set(widget, Prop::Format, format.wire());
    }

    pub fn columns_auto(&mut self, widget: WidgetId, min_width: f64) {
        self.set(widget, Prop::Columns, 0.0);
        self.set(widget, Prop::MinColumnWidth, min_width);
    }

    /// A row that flows (docs/layout-knobs-plan.md §2).
    pub fn wrap(&mut self, widget: WidgetId, on: bool) {
        self.set(widget, Prop::Wrap, on);
    }

    pub fn a11y_label(&mut self, widget: WidgetId, label: impl Into<LiveSource<StrKind>>) {
        self.set_live(widget, Prop::A11yLabel, label.into());
    }

    /// This widget's accessibility HINT: what ACTIVATING it does. Write it
    /// as a VERB PHRASE — "save the draft" — because VoiceOver speaks it as
    /// written while TalkBack prefixes "double tap to". Activation kinds
    /// only; the root rejects it elsewhere.
    pub fn a11y_hint(&mut self, widget: WidgetId, hint: impl Into<LiveSource<StrKind>>) {
        self.set_live(widget, Prop::A11yHint, hint.into());
    }

    /// One-shot commands: momentary verbs into widget-owned state, riding
    /// this transaction like any write. No state at rest, nothing to
    /// journal, and the widget answers through its normal occurrence path
    /// (a clear arrives back as TextChanged with empty text).
    pub fn clear(&mut self, widget: WidgetId) {
        self.ops.push(TxOp::WidgetCommand {
            widget,
            command: CommandKind::Clear,
        });
    }

    /// Give the widget keyboard focus (the post-submit refocus every
    /// real form wants).
    pub fn focus(&mut self, widget: WidgetId) {
        self.ops.push(TxOp::WidgetCommand {
            widget,
            command: CommandKind::Focus,
        });
    }

    /// Focus a text field and open the platform's emoji picker on it
    /// (docs/emoji-picker-plan.md): a chosen emoji arrives as the field's
    /// `text_changed`, like a typed character. [`Capabilities::emoji_picker`]
    /// says whether a picker opens; where none does, the field is focused.
    pub fn show_emoji_picker(&mut self, widget: WidgetId) {
        self.ops.push(TxOp::WidgetCommand {
            widget,
            command: CommandKind::EmojiPicker,
        });
    }

    /// Put text into a text widget programmatically. The widget is
    /// UNCONTROLLED: this is one write, and the field answers with its
    /// ordinary `text_changed`. A write that CHANGES the text drops the
    /// app's declared ranges and spends the field's native undo history,
    /// which is why undo's D7 treats it as an episode boundary.
    /// Whether an `own_undo` textarea's app has something to undo — what
    /// Edit>Undo's enablement reads while that textarea is focused.
    pub fn can_undo(&mut self, widget: WidgetId, on: bool) {
        self.set(widget, Prop::CanUndo, on);
    }

    /// Redo's twin.
    pub fn can_redo(&mut self, widget: WidgetId, on: bool) {
        self.set(widget, Prop::CanRedo, on);
    }

    pub fn set_text(&mut self, widget: WidgetId, text: &str) {
        self.set(widget, Prop::Text, text);
    }

    /// Declare the decorated ranges of a textarea, replacing whatever was
    /// declared before (docs/ranges-plan.md §3). Offsets are Rust string
    /// indices; an invalid one fails loudly here.
    pub fn highlight_ranges(
        &mut self,
        widget: WidgetId,
        ranges: impl IntoIterator<Item = std::ops::Range<usize>>,
    ) {
        self.ops.push(TxOp::HighlightRanges {
            widget,
            ranges: ranges
                .into_iter()
                .map(|r| TextRange::new(r.start as u64, r.end as u64))
                .collect(),
        });
    }

    /// Put the textarea's selection at one range (an empty range is a
    /// caret); refused as a no-op while the user is composing
    /// (docs/ranges-plan.md D4).
    pub fn select_range(&mut self, widget: WidgetId, range: std::ops::Range<usize>) {
        self.ops.push(TxOp::SelectRange {
            widget,
            range: TextRange::new(range.start as u64, range.end as u64),
        });
    }

    /// Replace a `rich` textarea's whole document: echoes nothing and, like
    /// [`Tx::set_text`], spends the native undo history (docs/undo-plan.md D7).
    pub fn set_document(&mut self, widget: WidgetId, document: &Document) {
        self.ctx.seed_document(widget.0, document);
        self.ops.push(TxOp::SetRichText {
            widget,
            text: document.text.clone(),
            runs: document.runs.clone(),
        });
    }

    /// One edit into a `rich` textarea: echoes nothing, never resets undo, and
    /// is held rather than refused mid-composition (docs/rich-text-plan.md R5).
    pub fn apply_edit(&mut self, widget: WidgetId, edit: &Edit) {
        self.ctx.absorb_edit(widget.0, TextRange::new(edit.start, edit.end), &edit.inserted, &edit.runs);
        self.ops.push(TxOp::ApplyEdit {
            widget,
            range: TextRange::new(edit.start, edit.end),
            inserted: edit.inserted.clone(),
            runs: edit.runs.clone(),
        });
    }

    /// Format the widget's CURRENT SELECTION through its own act — what a
    /// toolbar button sends; the widget answers through [`Messages::on_format`]
    /// (docs/rich-text-plan.md R1). Over a collapsed selection the attribute
    /// is armed for the next keystroke instead. `value` is `"true"` for a
    /// flag, the URL for `link`.
    pub fn format(&mut self, widget: WidgetId, name: &str, value: impl Into<AttrValue>) {
        self.ops.push(TxOp::FormatText {
            widget,
            name: name.to_owned(),
            value: Some(value.into().into()),
            range: None,
        });
    }

    /// One attribute over a BYTE RANGE of the document, the selection left
    /// where it is: a document write, echoed by nothing, legal on a rich
    /// label (docs/rich-text-plan.md §17). A `block` covers the range's whole
    /// paragraphs.
    pub fn format_range(&mut self, widget: WidgetId, range: std::ops::Range<usize>, name: &str, value: impl Into<AttrValue>) {
        // A silent document write moves the binding's own fold, as apply_edit
        // does (docs/rich-text-plan.md §17); a block covers whole paragraphs,
        // as the core snaps it.
        let range = self.ctx.ranged_act_bounds(widget.0, range, name);
        let text: String = value.into().into();
        let value = crate::richdoc::canonical_value(name, &text).unwrap_or_else(|why| panic!("kaya: format_range: {why}"));
        let value = value.as_deref();
        self.ctx.absorb_format(widget.0, range, name, value);
        self.ops.push(TxOp::FormatText {
            widget,
            name: name.to_owned(),
            value: value.map(str::to_owned),
            range: Some(range),
        });
    }

    /// The named acts (the review page's ruling 1, a later sugar pass —
    /// docs/rich-text-plan.md §18): each is [`Tx::format`] with its name,
    /// over the widget's own selection; removal stays [`Tx::unformat`].
    pub fn bold(&mut self, widget: WidgetId) {
        self.format(widget, "bold", "true");
    }

    pub fn italic(&mut self, widget: WidgetId) {
        self.format(widget, "italic", "true");
    }

    pub fn underline(&mut self, widget: WidgetId) {
        self.format(widget, "underline", "true");
    }

    pub fn strike(&mut self, widget: WidgetId) {
        self.format(widget, "strike", "true");
    }

    pub fn code(&mut self, widget: WidgetId) {
        self.format(widget, "code", "true");
    }

    pub fn link(&mut self, widget: WidgetId, url: &str) {
        self.format(widget, "link", url);
    }

    /// [`Tx::format_range`]'s removal.
    pub fn unformat_range(&mut self, widget: WidgetId, range: std::ops::Range<usize>, name: &str) {
        let range = self.ctx.ranged_act_bounds(widget.0, range, name);
        self.ctx.absorb_format(widget.0, range, name, None);
        self.ops.push(TxOp::FormatText {
            widget,
            name: name.to_owned(),
            value: None,
            range: Some(range),
        });
    }

    /// Take an attribute off the widget's current selection.
    pub fn unformat(&mut self, widget: WidgetId, name: &str) {
        self.ops.push(TxOp::FormatText { widget, name: name.to_owned(), value: None, range: None });
    }

    /// Make the selection's paragraphs `kind`; [`Block::Body`] clears.
    pub fn set_block(&mut self, widget: WidgetId, kind: Block) {
        self.format(widget, "block", kind.name());
    }

    /// Make the selection's paragraphs list items of `kind` (a heading or a
    /// code block becomes body); [`ListKind::None`] ends the list
    /// (docs/rich-document-plan.md §6). The core answers through
    /// [`Messages::on_format`].
    pub fn set_list(&mut self, widget: WidgetId, kind: ListKind) {
        self.format(widget, "list", kind.name());
    }

    /// One level deeper for each of the selection's paragraphs, to 8.
    pub fn indent(&mut self, widget: WidgetId) {
        self.format(widget, "indent", "+1");
    }

    /// One level shallower for each of the selection's paragraphs, to 0.
    pub fn outdent(&mut self, widget: WidgetId) {
        self.format(widget, "indent", "-1");
    }

    pub fn set_paragraph_align(&mut self, widget: WidgetId, align: ParagraphAlign) {
        self.format(widget, "align", align.name());
    }

    /// Check or uncheck the selection's checklist items.
    pub fn check_items(&mut self, widget: WidgetId, checked: bool) {
        if checked {
            self.format(widget, "checked", "true");
        } else {
            self.unformat(widget, "checked");
        }
    }

    /// The selection's text in a colour, `#RRGGBB` as it reads on a light
    /// page; automatic ink is [`Tx::unformat`] of `color` (RD4).
    pub fn color(&mut self, widget: WidgetId, rgb: &str) {
        self.format(widget, "color", rgb.to_ascii_uppercase().as_str());
    }

    /// The selection highlighted in `color`; removal is [`Tx::unformat`] of
    /// `highlight`, as automatic ink is of `color` (docs/highlight-plan.md H7).
    pub fn highlight(&mut self, widget: WidgetId, color: HighlightColor) {
        self.format(widget, "highlight", color.name());
    }

    /// Present the platform's own colour picker over the selection; each
    /// colour the user commits arrives as a `color` act through
    /// [`Messages::on_format`] (docs/rich-document-plan.md §5).
    pub fn pick_text_color(&mut self, widget: WidgetId) {
        self.ops.push(TxOp::WidgetCommand { widget, command: CommandKind::TextColor });
    }

    /// Scroll the textarea so a range is inside the viewport. A pure
    /// effect: undo does not put the scroll position back.
    pub fn reveal_range(&mut self, widget: WidgetId, range: std::ops::Range<usize>) {
        self.ops.push(TxOp::RevealRange {
            widget,
            range: TextRange::new(range.start as u64, range.end as u64),
        });
    }

    /// Scroll the For mounted in `container` so the row keyed `key` tops
    /// the viewport, clamped at the end (docs/scroll-to-plan.md). A pure
    /// effect; a key the collection does not hold scrolls nothing.
    pub fn scroll_to_row(&mut self, container: WidgetId, key: impl Into<Value>) {
        self.ops.push(TxOp::ScrollToRow { widget: container, key: key.into() });
    }

    /// Ask the platform to show `count` on the app's icon, 0 clearing it
    /// (docs/app-badge-plan.md). Never refused: [`Capabilities::badge`]
    /// says whether a number will appear.
    pub fn set_badge(&mut self, count: u32) {
        self.ops.push(TxOp::SetBadge { count });
    }

    /// A container takes its body as a closure and parents everything
    /// declared inside it through the ambient stack; [`Tx::container`]
    /// inside the body answers this container's own handle. The chain ends
    /// with [`Widget::id`], [`Widget::value`] for what the body returned,
    /// or [`Widget::into_parts`] for both.
    pub fn column<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> Widget<'_, 'a, R> {
        self.container_of(WidgetKind::Column, body)
    }

    pub fn row<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> Widget<'_, 'a, R> {
        self.container_of(WidgetKind::Row, body)
    }

    /// LAYERS (docs/layering-plan.md): the body's first child is the base,
    /// laid out as it would be alone in this container's place; every later
    /// child is drawn over it, placed in the base's box by [`Widget::place`]
    /// at this container's [`Widget::inset`], and takes every tap in its own box.
    pub fn layers<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> Widget<'_, 'a, R> {
        self.container_of(WidgetKind::Layers, body)
    }

    /// A vertical scroll viewport over EXACTLY ONE child — declare
    /// the content container inside the body (the scene rejects a
    /// second child at the root). Vertical-only in v1.
    pub fn scroll<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> Widget<'_, 'a, R> {
        self.container_of(WidgetKind::Scroll, body)
    }

    /// A LABELLED ROW (docs/forms-plan.md): `label` names the one control
    /// the body declares, with an optional trailing button after it. A
    /// column of nothing but these renders as the platform's form.
    pub fn labeled<R>(
        &mut self,
        label: impl Into<LiveSource<StrKind>>,
        body: impl FnOnce(&mut Self) -> R,
    ) -> Widget<'_, 'a, R> {
        let label = label.into();
        self.container_of(WidgetKind::Labeled, |tx| {
            let l = tx.widget(WidgetKind::Label);
            tx.set_live(l, Prop::Text, label);
            body(tx)
        })
    }

    /// An EXPANDER (docs/expander-plan.md): `text` is the header the user
    /// activates, the body its children, laid out as a column and kept alive
    /// while collapsed. Chain [`Widget::summary`], [`Widget::symbol`] and
    /// [`Widget::expanded`]; the user's toggle reaches [`Messages::on_toggle`].
    pub fn expander<R>(
        &mut self,
        text: impl Into<LiveSource<StrKind>>,
        body: impl FnOnce(&mut Self) -> R,
    ) -> Widget<'_, 'a, R> {
        let text = text.into();
        let w = self.container_of(WidgetKind::Expander, body);
        let id = w.id;
        w.tx.set_live(id, Prop::Text, text);
        Widget { id, out: w.out, tx: w.tx }
    }

    /// A grid laying its children out row-major into `columns` columns —
    /// each column takes its NATURAL width, aligned across rows;
    /// `spacing` is the inter-cell gap on both axes.
    pub fn grid<R>(
        &mut self,
        columns: usize,
        body: impl FnOnce(&mut Self) -> R,
    ) -> Widget<'_, 'a, R> {
        let w = self.container_of(WidgetKind::Grid, body);
        let id = w.id;
        w.tx.set(id, Prop::Columns, columns as f64);
        Widget { id, out: w.out, tx: w.tx }
    }

    /// A spacer: sugar for an empty grown column (weight 1).
    pub fn spacer(&mut self) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Column);
        self.set(w, Prop::Grow, 1.0);
        Widget { id: w, out: (), tx: self }
    }

    /// Declare more children into a container built earlier, typically from a
    /// handler: everything the body declares joins `container` after its
    /// existing children (docs/media-player-plan.md M16 (28)).
    pub fn within<R>(&mut self, container: WidgetId, body: impl FnOnce(&mut Self) -> R) -> R {
        self.parents.push(container.0);
        let out = body(self);
        self.parents.pop();
        out
    }

    fn container_of<R>(
        &mut self,
        kind: WidgetKind,
        body: impl FnOnce(&mut Self) -> R,
    ) -> Widget<'_, 'a, R> {
        let parent = self.widget(kind);
        self.parents.push(parent.0);
        let out = body(self);
        self.parents.pop();
        Widget { id: parent, out, tx: self }
    }

    /// A button with its caption.
    pub fn button(&mut self, text: &str) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Button);
        self.set(w, Prop::Text, text);
        Widget { id: w, out: (), tx: self }
    }

    /// A label bound to a signal.
    pub fn label(&mut self, signal: SignalId) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Label);
        self.bind(w, Prop::Text, signal);
        Widget { id: w, out: (), tx: self }
    }

    /// A label wearing the heading role, in one word (the h1 tradition):
    /// the platform's heading text style AND the accessibility heading
    /// trait, and on a grouped screen the section-header seat.
    pub fn heading(&mut self, signal: SignalId) -> Widget<'_, 'a> {
        self.label(signal).role(crate::Role::Heading)
    }

    /// A label wearing the caption role: the platform's footnote tier
    /// under the content it explains, and on a grouped screen the
    /// section-footer seat.
    pub fn caption(&mut self, signal: SignalId) -> Widget<'_, 'a> {
        self.label(signal).role(crate::Role::Caption)
    }

    /// A single-line text field; edits arrive in the occurrence loop.
    pub fn entry(&mut self) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Entry);
        Widget { id: w, out: (), tx: self }
    }

    /// A multi-line text editor; the entry's uncontrolled contract
    /// (edits arrive in the occurrence loop, clear/focus commands
    /// apply) over the platform's real multi-line editor.
    pub fn textarea(&mut self) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Textarea);
        Widget { id: w, out: (), tx: self }
    }

    /// A search field (docs/search-plan.md): the entry's contract under
    /// the platform's search chrome, filtering on every keystroke.
    pub fn search(&mut self) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Search);
        Widget { id: w, out: (), tx: self }
    }

    /// A secure field (docs/secure-entry-plan.md): the entry's contract with
    /// the platform masking what is typed. Its text still reaches
    /// [`Messages::on_change`] and [`Messages::on_submit`].
    pub fn secure_field(&mut self) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::SecureField);
        Widget { id: w, out: (), tx: self }
    }

    /// A number field holding `value` (docs/number-field-plan.md): typed,
    /// committed on Return, focus loss or a step, each commit one
    /// [`Messages::on_commit`]. `.min()`, `.max()` and `.step()` chain.
    pub fn number_field(&mut self, value: f64) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::NumberField);
        self.set(w, Prop::Value, value);
        Widget { id: w, out: (), tx: self }
    }

    /// A number field whose value binds a float signal; a write never echoes.
    pub fn number_field_bound(&mut self, value: SignalId) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::NumberField);
        self.bind(w, Prop::Value, value);
        Widget { id: w, out: (), tx: self }
    }

    /// A labeled checkbox; toggles arrive in the occurrence loop.
    pub fn checkbox(&mut self, text: &str) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Checkbox);
        self.set(w, Prop::Text, text);
        Widget { id: w, out: (), tx: self }
    }

    /// A progress bar: display-only, like label and image. `value`
    /// is the determinate fraction (0..=1, domain-checked at the
    /// root); `progress_indeterminate` is the activity-mode arm.
    pub fn progress(&mut self, value: f64) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Progress);
        self.set(w, Prop::Value, value);
        Widget { id: w, out: (), tx: self }
    }

    /// A drawing surface. `viewbox` is the coordinate system the ops are
    /// written in AND the canvas's natural size in points, which is what
    /// keeps one op stream identical on five platforms
    /// (docs/canvas-plan.md §3.2). Declare what it draws with
    /// [`Tx::draw`]; until then it is present and empty.
    pub fn canvas(&mut self, viewbox: Viewbox) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Canvas);
        // The viewbox rides the DRAWING on the wire, not a prop; remembered
        // here so a redraw in a later handler need not repeat it.
        self.ctx.viewboxes.borrow_mut().insert(w.0, viewbox);
        // A canvas is declared at its viewbox, empty, so its natural size is the viewbox before any drawing (docs/traps.md, a redraw canvas's natural size).
        self.draw(w, |_| {});
        Widget { id: w, out: (), tx: self }
    }

    /// What this canvas does with a track that is not its viewbox
    /// (docs/canvas-plan.md §3.2.1).
    pub fn size_policy(&mut self, w: WidgetId, policy: u32) {
        self.ops.push(TxOp::SetSizePolicy { widget: w, policy });
    }

    /// DECLARE the whole drawing on a canvas, replacing whatever was
    /// declared before. The closure reads as immediate-mode drawing and
    /// records: one atomic record is submitted when it returns.
    pub fn draw(&mut self, w: WidgetId, body: impl FnOnce(&mut Draw)) {
        let viewbox = *self.ctx.viewboxes.borrow().get(&w.0).unwrap_or_else(|| {
            panic!(
                "kaya: draw({w:?}) — that is not a canvas this app declared; a drawing \
                 is a declaration against the canvas it draws on \
                 (docs/canvas-plan.md §2.1)"
            )
        });
        let mut d = Draw { viewbox, ops: Vec::new() };
        body(&mut d);
        self.ops.push(TxOp::SetDrawing {
            widget: w,
            viewbox: (viewbox.0, viewbox.1),
            path: Vec::new(),
            ops: d.ops,
        });
    }

    /// The same, against a canvas TEMPLATE NODE: an empty path declares
    /// every stamped copy's drawing, keys outermost-first re-declare ONE
    /// copy's — a sparkline per row (`columns_at`'s addressing).
    pub fn draw_at(
        &mut self,
        node: TemplateNodeId,
        path: &Path,
        viewbox: Viewbox,
        body: impl FnOnce(&mut Draw),
    ) {
        let mut d = Draw { viewbox, ops: Vec::new() };
        body(&mut d);
        self.ops.push(TxOp::SetDrawing {
            widget: WidgetId(node.0),
            viewbox: (viewbox.0, viewbox.1),
            path: path.clone(),
            ops: d.ops,
        });
    }

    /// A progress bar in the platform's activity mode (no fraction).
    pub fn progress_indeterminate(&mut self) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Progress);
        self.set(w, Prop::Indeterminate, true);
        Widget { id: w, out: (), tx: self }
    }

    /// A slider over min..max at value; moves arrive in the
    /// occurrence loop.
    pub fn slider(&mut self, min: f64, max: f64, value: f64) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Slider);
        self.set(w, Prop::Min, min);
        self.set(w, Prop::Max, max);
        self.set(w, Prop::Value, value);
        Widget { id: w, out: (), tx: self }
    }

    /// A range over min..max with its thumbs at low and high
    /// (docs/range-plan.md): moves arrive through `on_range`, each
    /// gesture's settled pair through `on_range_commit`.
    pub fn range(&mut self, min: f64, max: f64, low: f64, high: f64) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Range);
        self.set(w, Prop::Min, min);
        self.set(w, Prop::Max, max);
        self.set(w, Prop::Low, low);
        self.set(w, Prop::High, high);
        Widget { id: w, out: (), tx: self }
    }

    /// A range whose thumbs bind two float signals; writes never echo.
    pub fn range_bound(&mut self, min: f64, max: f64, low: SignalId, high: SignalId) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Range);
        self.set(w, Prop::Min, min);
        self.set(w, Prop::Max, max);
        self.bind(w, Prop::Low, low);
        self.bind(w, Prop::High, high);
        Widget { id: w, out: (), tx: self }
    }

    /// A slider whose position binds a float signal. Property writes never
    /// echo an occurrence, so a handler's own writes cannot loop back.
    pub fn slider_bound(&mut self, min: f64, max: f64, value: SignalId) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Slider);
        self.set(w, Prop::Min, min);
        self.set(w, Prop::Max, max);
        self.bind(w, Prop::Value, value);
        Widget { id: w, out: (), tx: self }
    }

    /// A date picker holding `date` (docs/datetime-plan.md): the compact
    /// field that opens the platform's calendar. Committed picks arrive as
    /// `DateChanged` in the occurrence loop; `.min_date()`/`.max_date()`
    /// chain the range.
    pub fn date_picker(&mut self, date: crate::Date) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::DatePicker);
        self.set(w, Prop::Date, date);
        Widget { id: w, out: (), tx: self }
    }

    /// A date picker whose value binds a signal carrying a packed date
    /// (`Value::from(Date)`). Property writes never echo.
    pub fn date_picker_bound(&mut self, date: SignalId) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::DatePicker);
        self.bind(w, Prop::Date, date);
        Widget { id: w, out: (), tx: self }
    }

    /// A time picker holding `time`: hour and minute, the compact field
    /// that opens the platform's clock. `.minute_step()` chains the
    /// granularity.
    pub fn time_picker(&mut self, time: crate::Time) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::TimePicker);
        self.set(w, Prop::Time, time);
        Widget { id: w, out: (), tx: self }
    }

    pub fn time_picker_bound(&mut self, time: SignalId) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::TimePicker);
        self.bind(w, Prop::Time, time);
        Widget { id: w, out: (), tx: self }
    }

    /// A surface (docs/capture-plan.md §5): a rectangle showing the frames
    /// the app submits through [`AppCtx::surface_frames`], the last one
    /// kept; half their size until laid out otherwise, 320x240 before the
    /// first. Live zone only.
    pub fn surface(&mut self) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Surface);
        Widget { id: w, out: (), tx: self }
    }

    /// A colour picker holding `color` (docs/color-picker-plan.md): the
    /// platform's swatch, opening its colour surface. Settled choices
    /// arrive through `on_color`; `.alpha(true)` allows translucency.
    pub fn color_picker(&mut self, color: crate::Color) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::ColorPicker);
        self.set(w, Prop::Color, color);
        Widget { id: w, out: (), tx: self }
    }

    /// A video view showing `player` (docs/media-plan.md §3): the
    /// platform's own view with its controls off. `.fit()` chains. A player
    /// is shown by one video view at a time (§7b).
    pub fn video(&mut self, player: crate::protocol::PlayerId) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Video);
        self.set(w, Prop::Player, player);
        Widget { id: w, out: (), tx: self }
    }

    pub fn color_picker_bound(&mut self, color: SignalId) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::ColorPicker);
        self.bind(w, Prop::Color, color);
        Widget { id: w, out: (), tx: self }
    }

    /// A dropdown select over its options — each option becomes a label
    /// child (labels only, scene-checked), `selected` the initial 0-based
    /// index (domain-checked at the root against the option count).
    pub fn select(&mut self, options: &[&str], selected: usize) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Select);
        self.parents.push(w.0);
        for option in options {
            let label = self.widget(WidgetKind::Label);
            self.set(label, Prop::Text, *option);
        }
        self.parents.pop();
        self.set(w, Prop::Value, selected as f64);
        Widget { id: w, out: (), tx: self }
    }

    /// A radio group over its options — the choice contract
    /// ([`Self::select`]) in its inline presentation; same option
    /// children, same index semantics, same [`Messages::on_select`].
    pub fn radio(&mut self, options: &[&str], selected: usize) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Radio);
        self.parents.push(w.0);
        for option in options {
            let label = self.widget(WidgetKind::Label);
            self.set(label, Prop::Text, *option);
        }
        self.parents.pop();
        self.set(w, Prop::Value, selected as f64);
        Widget { id: w, out: (), tx: self }
    }

    /// A segmented control over its segments (docs/segmented-plan.md): the
    /// choice contract ([`Self::select`]) as a strip; same option children,
    /// same index semantics, same [`Messages::on_select`].
    pub fn segmented(&mut self, segments: &[&str], selected: usize) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Segmented);
        self.parents.push(w.0);
        for segment in segments {
            let label = self.widget(WidgetKind::Label);
            self.set(label, Prop::Text, *segment);
        }
        self.parents.pop();
        self.set(w, Prop::Value, selected as f64);
        Widget { id: w, out: (), tx: self }
    }

    /// A segmented control whose selected index binds a float signal; the
    /// app's write moves the selection and never echoes (G4).
    pub fn segmented_bound(&mut self, segments: &[&str], selected: SignalId) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Segmented);
        self.parents.push(w.0);
        for segment in segments {
            let label = self.widget(WidgetKind::Label);
            self.set(label, Prop::Text, *segment);
        }
        self.parents.pop();
        self.bind(w, Prop::Value, selected);
        Widget { id: w, out: (), tx: self }
    }

    /// A segmented control whose segments draw the platform's glyph for
    /// each symbol, each text kept as its accessible name and tooltip
    /// (docs/segmented-plan.md G3).
    pub fn segmented_symbols(
        &mut self,
        segments: &[(&str, crate::Symbol)],
        selected: usize,
    ) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Segmented);
        self.parents.push(w.0);
        for (name, symbol) in segments {
            let label = self.widget(WidgetKind::Label);
            self.set(label, Prop::Text, *name);
            self.set(label, Prop::Symbol, *symbol as i64);
        }
        self.parents.pop();
        self.set(w, Prop::Value, selected as f64);
        Widget { id: w, out: (), tx: self }
    }

    /// An image displaying encoded bytes: the toolkit decodes natively. The
    /// bytes ride the blob channel — one Arc'd copy in core memory, an
    /// 8-byte handle everywhere else — so a large image costs one
    /// registration copy and a decode, never a per-update re-copy.
    pub fn image(&mut self, bytes: impl Into<LiveSource<BlobKind>>) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Image);
        self.set_live(w, Prop::Source, bytes.into());
        Widget { id: w, out: (), tx: self }
    }

    /// One symbol of the vocabulary drawn on its own (docs/looks-plan.md
    /// §3.1): sized by `text_scale`, coloured by `tint`; decorative unless it
    /// carries an `a11y_label`.
    pub fn icon(&mut self, symbol: crate::Symbol) -> Widget<'_, 'a> {
        let w = self.widget(WidgetKind::Icon);
        self.set(w, Prop::Symbol, symbol as i64);
        Widget { id: w, out: (), tx: self }
    }

    /// Declare a collection of `T` records: a core-side keyed table a For
    /// renders. The element type IS the schema — `T::VARIANTS` goes on the
    /// wire here, one field-type list per constructor.
    pub fn collection<T: KayaSum>(&mut self) -> Collection<T> {
        let id = self.ctx.alloc_collection();
        self.ctx.register_collection(id);
        self.ops.push(TxOp::CreateCollection {
            id,
            variants: T::VARIANTS.iter().map(|s| s.to_vec()).collect(),
        });
        Collection {
            id,
            path: Vec::new(),
            _element: PhantomData,
        }
    }

    pub fn insert<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        key: impl Into<Value>,
        value: impl Into<T>,
    ) {
        let value = value.into();
        let (key, variant, record) = (key.into(), value.variant(), value.to_values());
        // ABSORPTION, on the one path every explicit key travels, so
        // hand-chosen and minted keys share one space safely.
        self.ctx.absorb_key(instance.id, &instance.path, &key);
        self.model_set(instance.id, &instance.path, &key, variant, &record);
        self.ops.push(TxOp::CollectionInsert {
            id: instance.id,
            path: instance.path.clone(),
            key,
            variant,
            record,
        });
        if instance.path.is_empty() {
            self.recompute_derived(instance.id);
        }
    }

    /// Insert a record under a key the binding authors, and hand the key
    /// back — for data with no identity of its own (DESIGN.md, the update
    /// algebra). The minted key only increases, even across undo.
    pub fn insert_fresh<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        value: impl Into<T>,
    ) -> i64 {
        let key = self.ctx.mint_key(instance.id, &instance.path);
        self.insert(instance, key, value);
        key
    }

    pub fn update<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        key: impl Into<Value>,
        value: impl Into<T>,
    ) {
        let value = value.into();
        let (key, variant, record) = (key.into(), value.variant(), value.to_values());
        self.model_set(instance.id, &instance.path, &key, variant, &record);
        self.ops.push(TxOp::CollectionUpdate {
            id: instance.id,
            path: instance.path.clone(),
            key,
            variant,
            record,
        });
        if instance.path.is_empty() {
            self.recompute_derived(instance.id);
        }
    }

    /// One field's delta: the model mutates one slot, the wire carries
    /// one value, and only bindings on that field re-resolve. The field
    /// token pins the value's type to the field's at compile time.
    pub fn update_field<T: KayaRecord, K, V>(
        &mut self,
        instance: &Collection<T>,
        key: impl Into<Value>,
        field: Field<K>,
        value: V,
    ) where
        K: ValueKind,
        V: KayaField<Kind = K>,
    {
        let (key, value) = (key.into(), value.to_value());
        self.model_set_field(instance.id, &instance.path, &key, field.index, &value);
        self.ops.push(TxOp::CollectionUpdateField {
            id: instance.id,
            path: instance.path.clone(),
            key,
            // A product's witnessed discriminant is always 0.
            variant: 0,
            field: field.index,
            value,
        });
        if instance.path.is_empty() {
            self.recompute_derived(instance.id);
        }
    }

    /// N7's conditional write (docs/network-images-plan.md): one record the
    /// core checks against the model it commits to. The binding's own model
    /// takes the same writes under the same guard, read from the same
    /// transaction's view. Reached through [`Collection::patch_if`].
    #[doc(hidden)]
    pub fn patch_if_raw<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        key: Value,
        variant: u32,
        guard_field: u32,
        guard: Value,
        changes: Vec<(u32, Value)>,
    ) {
        let holds = self
            .ctx
            .model
            .borrow()
            .get(&instance.id)
            .and_then(|instances| instances.iter().find(|i| i.path == instance.path))
            .and_then(|i| i.entries.iter().find(|(k, _, _)| *k == key))
            .is_some_and(|(_, held, record)| *held == variant && record.get(guard_field as usize) == Some(&guard));
        if holds {
            for (field, value) in &changes {
                self.model_set_field(instance.id, &instance.path, &key, *field, value);
            }
        }
        self.ops.push(TxOp::CollectionPatchIf {
            id: instance.id,
            path: instance.path.clone(),
            key,
            variant,
            guard_field,
            guard,
            changes,
        });
        if holds && instance.path.is_empty() {
            self.recompute_derived(instance.id);
        }
    }

    /// The discriminant an entry currently holds, or None for a
    /// missing key — the read the refined accessors match on.
    /// Transition code only, like items().
    pub fn variant_of<T: KayaSum>(
        &self,
        instance: &Collection<T>,
        key: &Value,
    ) -> Option<u32> {
        self.ctx
            .model
            .borrow()
            .get(&instance.id)
            .and_then(|instances| instances.iter().find(|i| i.path == instance.path))
            .and_then(|i| i.entries.iter().find(|(k, _, _)| k == key))
            .map(|(_, variant, _)| *variant)
    }

    /// One field's delta on one constructor, carrying the discriminant the
    /// caller witnessed in the match. Hidden because reaching it without
    /// that match is the unwitnessed write the surface exists to prevent.
    #[doc(hidden)]
    pub fn update_field_witnessed<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        key: Value,
        variant: u32,
        field: u32,
        value: Value,
    ) {
        debug_assert_eq!(
            self.variant_of(instance, &key),
            Some(variant),
            "kaya: refined patch outlived its match"
        );
        self.model_set_field(instance.id, &instance.path, &key, field, &value);
        self.ops.push(TxOp::CollectionUpdateField {
            id: instance.id,
            path: instance.path.clone(),
            key,
            variant,
            field,
            value,
        });
        if instance.path.is_empty() {
            self.recompute_derived(instance.id);
        }
    }

    /// Reposition an entry before another's: keys, never indices. A missing
    /// key or anchor fails here, at the call site; moving an entry before
    /// itself is a no-op.
    pub fn move_before<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        key: impl Into<Value>,
        anchor: impl Into<Value>,
    ) {
        self.move_entry(instance, key.into(), Some(anchor.into()));
    }

    /// Reposition an entry at the end of its collection.
    pub fn move_to_end<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        key: impl Into<Value>,
    ) {
        self.move_entry(instance, key.into(), None);
    }

    /// Reposition an entry at the front: sugar for move_before the current
    /// first key.
    pub fn move_to_front<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        key: impl Into<Value>,
    ) {
        let key = key.into();
        match self.keys_of(instance.id, &instance.path).into_iter().next() {
            Some(anchor) => self.move_entry(instance, key, Some(anchor)),
            None => panic!("kaya: move of missing key {key:?}"),
        }
    }

    /// Reposition an entry directly after another's: sugar for move_before
    /// the anchor's successor (move_to_end when the anchor is last).
    pub fn move_after<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        key: impl Into<Value>,
        anchor: impl Into<Value>,
    ) {
        let key = key.into();
        let anchor = anchor.into();
        let keys = self.keys_of(instance.id, &instance.path);
        assert!(keys.contains(&key), "kaya: move of missing key {key:?}");
        let at = keys
            .iter()
            .position(|k| k == &anchor)
            .unwrap_or_else(|| panic!("kaya: move after missing key {anchor:?}"));
        if key == anchor {
            return;
        }
        match keys.get(at + 1) {
            // Already directly after the anchor: order unchanged.
            Some(succ) if *succ == key => {}
            Some(succ) => {
                let succ = succ.clone();
                self.move_entry(instance, key, Some(succ));
            }
            None => self.move_entry(instance, key, None),
        }
    }

    fn move_entry<T: KayaSum>(
        &mut self,
        instance: &Collection<T>,
        key: Value,
        before: Option<Value>,
    ) {
        if before.as_ref() == Some(&key) {
            // Order unchanged and nothing travels — but the key must
            // exist, the check the scene would make.
            assert!(
                self.keys_of(instance.id, &instance.path).contains(&key),
                "kaya: move of missing key {key:?}"
            );
            return;
        }
        self.model_move(instance.id, &instance.path, &key, before.as_ref());
        self.ops.push(TxOp::CollectionMove {
            id: instance.id,
            path: instance.path.clone(),
            key,
            before,
        });
        if instance.path.is_empty() {
            self.recompute_derived(instance.id);
        }
    }

    fn keys_of(&self, collection: CollectionId, path: &[Value]) -> Vec<Value> {
        self.ctx
            .model
            .borrow()
            .get(&collection)
            .and_then(|instances| instances.iter().find(|i| i.path == path))
            .map(|i| i.entries.iter().map(|(k, _, _)| k.clone()).collect())
            .unwrap_or_default()
    }

    fn model_move(
        &mut self,
        collection: CollectionId,
        path: &[Value],
        key: &Value,
        before: Option<&Value>,
    ) {
        self.touch(collection);
        let mut model = self.ctx.model.borrow_mut();
        let instance = model
            .get_mut(&collection)
            .and_then(|instances| instances.iter_mut().find(|i| i.path == path))
            .unwrap_or_else(|| panic!("kaya: move of missing key {key:?}"));
        // The scene's own checks, made where the guest can see the stack.
        // Both validated before anything mutates.
        let pos = instance
            .entries
            .iter()
            .position(|(k, _, _)| k == key)
            .unwrap_or_else(|| panic!("kaya: move of missing key {key:?}"));
        if let Some(anchor) = before {
            assert!(
                instance.entries.iter().any(|(k, _, _)| k == anchor),
                "kaya: move before missing key {anchor:?}"
            );
        }
        let entry = instance.entries.remove(pos);
        let at = match before {
            Some(anchor) => instance
                .entries
                .iter()
                .position(|(k, _, _)| k == anchor)
                .expect("anchor presence checked above"),
            None => instance.entries.len(),
        };
        instance.entries.insert(at, entry);
    }

    pub fn remove<T: KayaSum>(&mut self, instance: &Collection<T>, key: impl Into<Value>) {
        let key = key.into();
        self.model_remove(instance.id, &instance.path, &key);
        self.ops.push(TxOp::CollectionRemove {
            id: instance.id,
            path: instance.path.clone(),
            key,
        });
        if instance.path.is_empty() {
            self.recompute_derived(instance.id);
        }
    }

    /// Declare the column header bar on a For's container — the expression
    /// forms' spelling; the statement form's is `rows(tx).columns(...)`.
    /// The row template's root must be a `row` of exactly one cell per
    /// column, refused loudly otherwise (docs/tables-plan.md).
    pub fn columns(&mut self, w: WidgetId, titles: &[&str], sort: Sort) {
        self.ops.push(TxOp::SetColumnHeaders {
            widget: w,
            sorted: sort.sorted,
            direction: sort.direction,
            path: Vec::new(),
            titles: titles.iter().map(|t| (*t).to_owned()).collect(),
        });
    }

    /// Re-declare one stamped copy's header bar after its sort request.
    /// An empty path re-declares the template-wide bar for every copy.
    pub fn columns_at(
        &mut self,
        node: TemplateNodeId,
        path: &Path,
        titles: &[&str],
        sort: Sort,
    ) {
        self.ops.push(TxOp::SetColumnHeaders {
            widget: WidgetId(node.0),
            sorted: sort.sorted,
            direction: sort.direction,
            path: path.clone(),
            titles: titles.iter().map(|t| (*t).to_owned()).collect(),
        });
    }

    /// A For over `collection`: the closure declares the template, a
    /// blueprint stamped once per entry. Returns the For's widget id beside
    /// the body's result, which is how handles declared inside the template
    /// reach the handlers.
    pub fn for_each<T: KayaSum, R>(
        &mut self,
        collection: &Collection<T>,
        body: impl FnOnce(&mut Tpl<'_, '_>) -> R,
    ) -> (WidgetId, R) {
        assert_root(collection);
        let id = self.ctx.alloc_widget();
        // The For parents into the enclosing scope, but the record must
        // land after template_end: an add_child inside the blueprint would
        // cross zones.
        let parent = self.current_parent();
        self.ops.push(TxOp::CreateFor {
            id: id.0,
            collection: collection.id,
        });
        self.ctx.open_fors.borrow_mut().push(collection.id);
        self.parents.push(0);
        let out = body(&mut Tpl { tx: self });
        self.parents.pop();
        self.ctx.open_fors.borrow_mut().pop();
        self.ops.push(TxOp::TemplateEnd);
        if parent != 0 {
            self.ops.push(TxOp::AddChild {
                parent: WidgetId(parent),
                child: WidgetId(id.0),
            });
        }
        (id, out)
    }

    /// A For over a sum eliminates it: the cases record declares one
    /// blueprint per constructor, held total by the compiler.
    pub fn for_each_sum<T: KayaSum, C: KayaCases<T>>(
        &mut self,
        collection: &Collection<T>,
        cases: C,
    ) -> (WidgetId, C::Out) {
        self.for_each(collection, |t| cases.declare(t))
    }

    /// A When over a Bool signal: stamps its template on true, unstamps
    /// on false. Returns the When's widget id alongside the body's
    /// result.
    pub fn when<R>(
        &mut self,
        signal: SignalId,
        body: impl FnOnce(&mut Tpl<'_, '_>) -> R,
    ) -> (WidgetId, R) {
        let id = self.ctx.alloc_widget();
        let parent = self.current_parent();
        self.ops.push(TxOp::CreateWhen { id: id.0, signal });
        self.parents.push(0);
        let out = body(&mut Tpl { tx: self });
        self.parents.pop();
        self.ops.push(TxOp::TemplateEnd);
        if parent != 0 {
            self.ops.push(TxOp::AddChild {
                parent: WidgetId(parent),
                child: WidgetId(id.0),
            });
        }
        (id, out)
    }

    /// Mount into the default window; per-window targets arrive with the
    /// window vocabulary.
    pub fn mount(&mut self, root: WidgetId) {
        self.mount_in(DEFAULT_WINDOW, root);
    }

    /// Mount a root into a specific window — mounting presents an
    /// auxiliary.
    pub fn mount_in(&mut self, window: WindowId, root: WidgetId) {
        self.ops.push(TxOp::Mount { window, root });
    }

    // Menu items live in their OWN guest-allocated id space, so cross-use
    // with a widget or surface id is a compile error. Declaring one inside
    // a container body parents NOTHING through the ambient stack. Topology
    // is append-only; nothing is removed in v1 (DESIGN.md, Menus).

    /// The floor: create a menu item of `kind` in the menu-item id
    /// space. The chains above ([`WindowRef::menu`],
    /// [`Tx::context_menu`], [`Tx::menu`]) ride exactly this.
    pub fn menu_item(&mut self, kind: MenuItemKind) -> MenuItemId {
        let item = self.ctx.alloc_menu_item();
        self.ops.push(TxOp::MenuItemCreate { item, kind });
        item
    }

    /// The floor: append `child` under grouping node `parent`
    /// (single-parent). The closed grammar and the depth cap are root
    /// errors.
    pub fn append_menu_item(&mut self, parent: MenuItemId, child: MenuItemId) {
        self.ops.push(TxOp::MenuItemAppend { parent, child });
    }

    /// The floor: append a top-level grouping node to `window`'s command
    /// catalog. The sugar spelling is [`WindowRef::menu`] /
    /// [`WindowRef::radio_group`].
    pub fn menubar_append(&mut self, window: WindowId, item: MenuItemId) {
        self.ops.push(TxOp::MenubarAppend { window, item });
    }

    /// Set a menu property to a constant ([`MenuProp`]; the floor the menu
    /// chains ride). A `shortcut` set through the floor must already be the
    /// CANONICAL wire spelling — the core validates and rejects, it never
    /// rewrites guest data. The chains normalize before emitting.
    pub fn set_menu_prop(&mut self, item: MenuItemId, prop: MenuProp, value: impl Into<Value>) {
        self.ops.push(TxOp::SetMenuProp {
            item,
            prop,
            value: PropValue::Const(value.into()),
        });
    }

    /// Bind a signal-bindable menu property (`label`, `enabled`,
    /// `checked`, `value`). `icon`, `primary` and `shortcut` are
    /// const-only — the root rejects a signal source on them.
    pub fn bind_menu_prop(&mut self, item: MenuItemId, prop: MenuProp, signal: SignalId) {
        self.ops.push(TxOp::SetMenuProp {
            item,
            prop,
            value: PropValue::Signal(signal),
        });
    }

    /// The floor: attach context-catalog root `item` to a live widget.
    /// Entry and Textarea reject attachment at the root — the editable
    /// text controls keep their native edit menus (dress).
    pub fn context_attach(&mut self, widget: WidgetId, item: MenuItemId) {
        self.ops.push(TxOp::ContextAttach { widget, item });
    }

    /// A context menu on a LIVE widget: the body declares the catalog's root
    /// items, each created and attached eagerly, and calling it again appends
    /// more roots. A template node takes [`Tx::context_catalog`] +
    /// [`Tpl::context_menu`] instead, since items are live and shared across
    /// stamped copies. Context items take no shortcuts, by type.
    pub fn context_menu<R>(
        &mut self,
        widget: WidgetId,
        body: impl FnOnce(&mut MenuItems<'_, 'a, ContextAnchor>) -> R,
    ) -> R {
        let mut items = MenuItems {
            tx: self,
            slot: ItemSlot::Widget(widget),
            roots: Vec::new(),
            _anchor: PhantomData,
        };
        body(&mut items)
    }

    /// Build a context catalog unanchored — free root items for a
    /// template-node anchor, attached by [`Tpl::context_menu`] inside the
    /// template. The borrow checker holds that zone wall:
    ///
    /// ```compile_fail
    /// fn zone_rule(tx: &mut kaya::Tx<'_>, groups: &kaya::Collection<String>) {
    ///     tx.for_each(groups, |t| {
    ///         tx.context_catalog(|m| {}); // cannot borrow `tx`: the body records a blueprint
    ///     });
    /// }
    /// ```
    pub fn context_catalog<R>(
        &mut self,
        body: impl FnOnce(&mut MenuItems<'_, 'a, ContextAnchor>) -> R,
    ) -> (ContextCatalog, R) {
        let mut items = MenuItems {
            tx: self,
            slot: ItemSlot::Free,
            roots: Vec::new(),
            _anchor: PhantomData,
        };
        let out = body(&mut items);
        let roots = std::mem::take(&mut items.roots);
        (ContextCatalog { roots }, out)
    }

    /// The prop/append proxy for a RETAINED menu item, and the
    /// append-at-any-time spelling. The root rejects a misapplied prop.
    /// Programmatic `checked`/`value` writes are configuration and stay
    /// QUIET (the echo doctrine).
    pub fn menu(&mut self, item: MenuItemId) -> MenuItemRef<'_, 'a> {
        MenuItemRef { tx: self, item }
    }

    /// Send the batch and wake the main loop to apply it. The model
    /// edits stand: they are exactly what was sent.
    pub fn commit(self) {
        self.commit_inner();
    }

    fn commit_inner(mut self) -> bool {
        for (collection, derived) in self.pending_derived.drain(..) {
            self.ctx.derived.borrow_mut().entry(collection).or_default().push(derived);
        }
        self.committed = true;
        let mut ops = take_pending_routes();
        ops.append(&mut self.ctx.pending_ops.borrow_mut());
        if ops.is_empty() {
            ops = std::mem::take(&mut self.ops);
        } else {
            ops.append(&mut self.ops);
        }
        #[cfg(all(feature = "harness", any(target_os = "windows", target_os = "linux", test)))]
        crate::media::source_submitted(&ops, None);
        self.ctx.count_sources(&ops);
        if self.ctx.transactions.send(ops).is_ok() {
            #[cfg(any(
                target_os = "macos",
                target_os = "windows",
                target_os = "linux",
                target_os = "ios",
                target_os = "android"
            ))]
            crate::backend::ring_doorbell();
            true
        } else {
            false
        }
    }
}

/// The for-statement tracer over a collection's rows: the loop body runs
/// once, authoring the blueprint, and the row's Drop closes the template
/// and parents the For into the enclosing container scope. RAII makes the
/// close structural — break- and panic-safe, and while the row lives the
/// transaction is unreachable except through it.
pub struct Rows<'t, 'b, I = WidgetId> {
    tx: Option<&'t mut Tx<'b>>,
    collection: CollectionId,
    /// The For's own id, allocated at construction so the builder
    /// chain can hand it out before iteration begins.
    for_id: I,
    /// Emitted by the Row's Drop AFTER the template closes: set_columns
    /// validates the row template against the declared arity, so it must
    /// follow the bodies (docs/tables-plan.md).
    columns: Option<(Vec<String>, Sort)>,
}

impl<I: for_scope::Id> Rows<'_, '_, I> {
    /// Declare the column header bar: one title per column, plus the
    /// indicator. The row template's root must be a `row` of exactly one
    /// cell per column — the core refuses a mismatch loudly.
    pub fn columns(mut self, titles: &[&str], sort: Sort) -> Self {
        self.columns_decl(titles.iter().map(|t| (*t).to_owned()).collect(), sort);
        self
    }

    fn columns_decl(&mut self, titles: Vec<String>, sort: Sort) {
        self.columns = Some((titles, sort));
    }

}

impl Rows<'_, '_, WidgetId> {
    /// The live For's container handle.
    pub fn id(&self) -> WidgetId {
        self.for_id
    }

    /// Register the header-click handler as part of the chain: handlers
    /// scope to their creator, and the table's creator is this For.
    pub fn on_sort<M>(
        self,
        msgs: &Messages<M>,
        f: impl Fn(u32) -> M + 'static,
    ) -> Self {
        msgs.on_sort(self.id(), f);
        self
    }
}

impl Rows<'_, '_, TemplateNodeId> {
    /// The nested For's template node, shared by all stamped copies.
    pub fn id(&self) -> TemplateNodeId {
        self.for_id
    }

    /// A stamped copy's sort request carries its outermost-first key path.
    ///
    /// ```compile_fail
    /// fn cannot_drop_the_path(
    ///     table: &kaya::Collection<String>,
    ///     t: &mut kaya::Tpl<'_, '_>,
    ///     msgs: &kaya::Messages<()>,
    /// ) {
    ///     let _ = table.rows(t).on_sort(msgs, |_column| ());
    /// }
    /// ```
    ///
    /// ```
    /// fn keeps_the_path(
    ///     table: &kaya::Collection<String>,
    ///     t: &mut kaya::Tpl<'_, '_>,
    ///     msgs: &kaya::Messages<()>,
    /// ) {
    ///     let _ = table.rows(t).on_sort(msgs, |_path, _column| ());
    /// }
    /// ```
    pub fn on_sort<M>(
        self,
        msgs: &Messages<M>,
        f: impl Fn(Path, u32) -> M + 'static,
    ) -> Self {
        msgs.on_sort_node(self.id(), f);
        self
    }
}

/// The header bar's sort indicator (docs/tables-plan.md): the GUEST's
/// declaration, re-sent with the new state after it handles a sort request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub(crate) sorted: u32,
    pub(crate) direction: u32,
}

impl Sort {
    /// No indicator — the unsorted bar.
    pub fn none() -> Self {
        Sort { sorted: crate::wire::SORT_NONE, direction: crate::wire::SORT_ASC }
    }
    /// Ascending on `column` (0-based, in the declared order).
    pub fn asc(column: u32) -> Self {
        Sort { sorted: column, direction: crate::wire::SORT_ASC }
    }
    /// Descending on `column`.
    pub fn desc(column: u32) -> Self {
        Sort { sorted: column, direction: crate::wire::SORT_DESC }
    }
}

/// A canvas's coordinate system AND its natural size in
/// device-independent points (docs/canvas-plan.md §3.2). The op stream
/// is written in these units on every platform and in every language, so
/// a scene can freeze it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewbox(pub f64, pub f64);

/// The paint ROLE an op names. Never RGB: the roles resolve in the core
/// per appearance, so a series line is legible in both modes and the
/// buffer is byte-identical per mode (§3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    /// The line.
    Series,
    /// The area under it.
    SeriesFill,
    /// Gridlines.
    Grid,
    /// Axis lines and tick labels.
    Axis,
    /// The plot background.
    Ground,
    /// A series in the day's direction and the area under it: kaya's own
    /// green and red per mode (docs/looks-plan.md §3.3).
    Up,
    Down,
    UpFill,
    DownFill,
}

impl Paint {
    fn raw(self) -> i64 {
        match self {
            Paint::Series => crate::wire::PAINT_SERIES,
            Paint::SeriesFill => crate::wire::PAINT_SERIES_FILL,
            Paint::Grid => crate::wire::PAINT_GRID,
            Paint::Axis => crate::wire::PAINT_AXIS,
            Paint::Ground => crate::wire::PAINT_GROUND,
            Paint::Up => crate::wire::PAINT_UP,
            Paint::Down => crate::wire::PAINT_DOWN,
            Paint::UpFill => crate::wire::PAINT_UP_FILL,
            Paint::DownFill => crate::wire::PAINT_DOWN_FILL,
        }
    }
}

/// Which way a fill resolves its own crossings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRule {
    Nonzero,
    EvenOdd,
}

/// SVG's `text-anchor`: which end of the run sits at the anchor point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Start,
    Middle,
    End,
}

/// SVG's `dominant-baseline`: which horizontal line of the run sits at
/// the anchor point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextBaseline {
    Alphabetic,
    Middle,
    Top,
    Bottom,
}

/// The drawing scope's recorder: the calls read as immediate-mode drawing
/// and are recorded, ONE record submitted when the scope closes
/// (docs/canvas-plan.md §2.1).
pub struct Draw {
    viewbox: Viewbox,
    ops: Vec<Value>,
}

impl Draw {
    /// The viewbox this drawing is written in, so a chart can compute its
    /// own extents without the app carrying the numbers twice.
    pub fn viewbox(&self) -> Viewbox {
        self.viewbox
    }

    fn op(&mut self, code: i64) -> &mut Self {
        self.ops.push(Value::I64(code));
        self
    }

    fn xy(&mut self, x: f64, y: f64) -> &mut Self {
        self.ops.push(Value::F64(x));
        self.ops.push(Value::F64(y));
        self
    }

    /// Start a subpath at (x, y).
    pub fn move_to(&mut self, x: f64, y: f64) -> &mut Self {
        self.op(crate::wire::DRAW_MOVE_TO).xy(x, y)
    }

    /// Extend the current subpath to (x, y).
    pub fn line_to(&mut self, x: f64, y: f64) -> &mut Self {
        self.op(crate::wire::DRAW_LINE_TO).xy(x, y)
    }

    /// Close the current subpath.
    pub fn close(&mut self) -> &mut Self {
        self.op(crate::wire::DRAW_CLOSE)
    }

    /// `move_to` the first point and `line_to` the rest.
    pub fn polyline(&mut self, points: &[(f64, f64)]) -> &mut Self {
        for (i, (x, y)) in points.iter().enumerate() {
            if i == 0 {
                self.move_to(*x, *y);
            } else {
                self.line_to(*x, *y);
            }
        }
        self
    }

    /// Stroke the built path and clear it. `width` is in
    /// device-independent points and does NOT carry the viewbox stretch,
    /// so a 1pt gridline is 1pt at every canvas size.
    pub fn stroke(&mut self, paint: Paint, width: f64) -> &mut Self {
        self.op(crate::wire::DRAW_STROKE);
        self.ops.push(Value::I64(paint.raw()));
        self.ops.push(Value::F64(width));
        self
    }

    /// Fill the built path and clear it.
    pub fn fill(&mut self, paint: Paint, rule: FillRule) -> &mut Self {
        self.op(crate::wire::DRAW_FILL);
        self.ops.push(Value::I64(paint.raw()));
        self.ops.push(Value::I64(match rule {
            FillRule::Nonzero => crate::wire::FILL_NONZERO,
            FillRule::EvenOdd => crate::wire::FILL_EVEN_ODD,
        }));
        self
    }

    /// Select the face for subsequent text ops. `asset` is an ordinary asset
    /// name; `""` is kaya's own embedded default face, which is why a canvas
    /// can always draw text (§4.2). `size` is in device-independent points.
    pub fn font(&mut self, asset: &str, size: f64, weight: i64) -> &mut Self {
        self.op(crate::wire::DRAW_FONT);
        self.ops.push(Value::Str(asset.to_owned()));
        self.ops.push(Value::F64(size));
        self.ops.push(Value::I64(weight));
        self
    }

    /// Draw ONE LINE with its anchor at (x, y). A line break in `s` is
    /// refused by the core: line breaking is a layout engine kaya's
    /// canvas deliberately does not have (§3.3).
    pub fn text(
        &mut self,
        x: f64,
        y: f64,
        s: &str,
        paint: Paint,
        align: TextAlign,
        baseline: TextBaseline,
    ) -> &mut Self {
        self.op(crate::wire::DRAW_TEXT);
        self.ops.push(Value::F64(x));
        self.ops.push(Value::F64(y));
        self.ops.push(Value::I64(paint.raw()));
        self.ops.push(Value::I64(match align {
            TextAlign::Start => crate::wire::TEXT_ALIGN_START,
            TextAlign::Middle => crate::wire::TEXT_ALIGN_MIDDLE,
            TextAlign::End => crate::wire::TEXT_ALIGN_END,
        }));
        self.ops.push(Value::I64(match baseline {
            TextBaseline::Alphabetic => crate::wire::TEXT_BASELINE_ALPHABETIC,
            TextBaseline::Middle => crate::wire::TEXT_BASELINE_MIDDLE,
            TextBaseline::Top => crate::wire::TEXT_BASELINE_TOP,
            TextBaseline::Bottom => crate::wire::TEXT_BASELINE_BOTTOM,
        }));
        self.ops.push(Value::Str(s.to_owned()));
        self
    }

    /// Draw a core-held image (a reader's frame, a loaded image) into the
    /// rectangle at (x, y), `w` by `h` (docs/media-plan.md §8 ruling 3).
    /// kaya rasterizes it with the rest of the drawing; an image that holds
    /// no picture, or was released, is refused.
    pub fn image(&mut self, image: crate::protocol::ImageId, x: f64, y: f64, w: f64, h: f64) -> &mut Self {
        self.op(crate::wire::DRAW_IMAGE);
        self.ops.push(Value::I64(image.0 as i64));
        self.xy(x, y).xy(w, h)
    }
}

impl<'t, 'b, I: for_scope::Id> Iterator for Rows<'t, 'b, I> {
    type Item = Row<'t, 'b>;

    fn next(&mut self) -> Option<Row<'t, 'b>> {
        let tx = self.tx.take()?;
        let id = self.for_id.raw();
        let parent = tx.current_parent();
        tx.ops.push(TxOp::CreateFor {
            id,
            collection: self.collection,
        });
        tx.ctx.open_fors.borrow_mut().push(self.collection);
        tx.parents.push(0);
        Some(Row {
            tx: Some(tx),
            for_id: id,
            parent,
            columns: self.columns.take(),
        })
    }
}

/// SEALED: `zone_tx` hands out the transaction from inside a template body,
/// which the template-zone discipline forbids. A `#[doc(hidden)]` method
/// would still be callable; a trait in a private module cannot be named
/// outside this crate.
mod for_scope {
    use super::{TemplateNodeId, Tx, WidgetId};

    pub trait Id: Copy {
        fn alloc(tx: &Tx<'_>) -> Self;
        fn raw(self) -> u64;
    }

    impl Id for WidgetId {
        fn alloc(tx: &Tx<'_>) -> Self {
            tx.ctx.alloc_widget()
        }

        fn raw(self) -> u64 {
            self.0
        }
    }

    impl Id for TemplateNodeId {
        fn alloc(tx: &Tx<'_>) -> Self {
            tx.ctx.alloc_node()
        }

        fn raw(self) -> u64 {
            self.0
        }
    }

    pub trait Zone<'b> {
        type RowsId: Id;
        fn zone_tx(&mut self) -> &mut Tx<'b>;
    }
}

/// The zone a For is being traced in: the live tree (a [`Tx`]) or another
/// template's body (a [`Tpl`] or a [`Row`]).
///
/// Taking a scope does not hand the transaction back to the guest; the one
/// method that could is sealed away:
///
/// ```compile_fail
/// fn zone_rule(t: &mut kaya::Tpl<'_, '_>, todos: &kaya::Collection<String>) {
///     t.zone_tx().len(todos); // no such method: the trait is unnameable
/// }
/// ```
pub trait ForScope<'b>: for_scope::Zone<'b> {}

impl<'b, T: for_scope::Zone<'b>> ForScope<'b> for T {}

impl<'b> for_scope::Zone<'b> for Tx<'b> {
    type RowsId = WidgetId;
    fn zone_tx(&mut self) -> &mut Tx<'b> {
        self
    }
}

impl<'b> for_scope::Zone<'b> for Tpl<'_, 'b> {
    type RowsId = TemplateNodeId;
    fn zone_tx(&mut self) -> &mut Tx<'b> {
        self.tx
    }
}

impl<'b> for_scope::Zone<'b> for Row<'_, 'b> {
    type RowsId = TemplateNodeId;
    fn zone_tx(&mut self) -> &mut Tx<'b> {
        self.tx.as_mut().expect("kaya: row used after close")
    }
}

/// One traced row: the template surface, borrowed out of the
/// transaction for exactly the loop body's extent.
pub struct Row<'t, 'b> {
    tx: Option<&'t mut Tx<'b>>,
    for_id: u64,
    parent: u64,
    columns: Option<(Vec<String>, Sort)>,
}

impl<'b> Row<'_, 'b> {
    fn tpl(&mut self) -> Tpl<'_, 'b> {
        Tpl {
            tx: self.tx.as_mut().expect("kaya: row used after close"),
        }
    }

    pub fn widget(&mut self, kind: WidgetKind) -> TemplateNodeId {
        self.tpl().widget(kind)
    }

    pub fn label(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        self.tpl().label(src)
    }

    pub fn heading(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        self.tpl().heading(src)
    }

    pub fn caption(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        self.tpl().caption(src)
    }

    pub fn checkbox(&mut self, src: impl Into<TplSource<BoolKind>>) -> TemplateNodeId {
        self.tpl().checkbox(src)
    }

    pub fn date_picker(&mut self, src: impl Into<TplSource<DateKind>>) -> TemplateNodeId {
        self.tpl().date_picker(src)
    }

    pub fn time_picker(&mut self, src: impl Into<TplSource<TimeKind>>) -> TemplateNodeId {
        self.tpl().time_picker(src)
    }

    pub fn color_picker(&mut self, src: impl Into<TplSource<ColorKind>>) -> TemplateNodeId {
        self.tpl().color_picker(src)
    }

    pub fn video(&mut self, src: impl Into<TplSource<PlayerKind>>) -> TemplateNodeId {
        self.tpl().video(src)
    }

    pub fn button(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        self.tpl().button(src)
    }

    pub fn row<R>(&mut self, body: impl FnOnce(&mut Tpl<'_, 'b>) -> R) -> (TemplateNodeId, R) {
        self.tpl().row(body)
    }

    pub fn column<R>(&mut self, body: impl FnOnce(&mut Tpl<'_, 'b>) -> R) -> (TemplateNodeId, R) {
        self.tpl().column(body)
    }

    pub fn layers<R>(&mut self, body: impl FnOnce(&mut Tpl<'_, 'b>) -> R) -> (TemplateNodeId, R) {
        self.tpl().layers(body)
    }

    // THE REST OF THE ZONE, forwarded. Row is the for-STATEMENT façade
    // over the same template, so a constructor that exists on Tpl and not
    // here is reachable through `for row in rows` and not through
    // `for_each` — a difference no guest should have to know. The pair is
    // held level by check-sugar-surface's Row clause.

    pub fn entry(&mut self) -> TemplateNodeId {
        self.tpl().entry()
    }

    pub fn entry_bound(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        self.tpl().entry_bound(src)
    }

    pub fn textarea(&mut self) -> TemplateNodeId {
        self.tpl().textarea()
    }

    pub fn textarea_bound(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        self.tpl().textarea_bound(src)
    }

    pub fn textarea_rich_bound(&mut self, src: impl Into<TplSource<BlobKind>>) -> TemplateNodeId {
        self.tpl().textarea_rich_bound(src)
    }

    pub fn search(&mut self) -> TemplateNodeId {
        self.tpl().search()
    }

    pub fn number_field(&mut self, src: impl Into<TplSource<F64Kind>>) -> TemplateNodeId {
        self.tpl().number_field(src)
    }

    pub fn search_bound(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        self.tpl().search_bound(src)
    }

    pub fn secure_field(&mut self) -> TemplateNodeId {
        self.tpl().secure_field()
    }

    pub fn secure_field_bound(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        self.tpl().secure_field_bound(src)
    }

    pub fn scroll<R>(&mut self, body: impl FnOnce(&mut Tpl<'_, 'b>) -> R) -> (TemplateNodeId, R) {
        self.tpl().scroll(body)
    }

    pub fn grid<R>(
        &mut self,
        columns: usize,
        body: impl FnOnce(&mut Tpl<'_, 'b>) -> R,
    ) -> (TemplateNodeId, R) {
        self.tpl().grid(columns, body)
    }

    pub fn spacer(&mut self) -> TemplateNodeId {
        self.tpl().spacer()
    }

    pub fn labeled<R>(
        &mut self,
        label: impl Into<TplSource<StrKind>>,
        body: impl FnOnce(&mut Tpl<'_, 'b>) -> R,
    ) -> (TemplateNodeId, R) {
        self.tpl().labeled(label, body)
    }

    pub fn expander<R>(
        &mut self,
        text: impl Into<TplSource<StrKind>>,
        expanded: impl Into<TplSource<BoolKind>>,
        body: impl FnOnce(&mut Tpl<'_, 'b>) -> R,
    ) -> (TemplateNodeId, R) {
        self.tpl().expander(text, expanded, body)
    }

    pub fn summary(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.tpl().summary(node, src)
    }

    pub fn symbol(&mut self, node: TemplateNodeId, src: impl Into<TplSource<SymbolKind>>) {
        self.tpl().symbol(node, src)
    }

    pub fn titled(&mut self, node: TemplateNodeId) {
        self.tpl().titled(node)
    }

    pub fn progress(&mut self, src: impl Into<TplSource<F64Kind>>) -> TemplateNodeId {
        self.tpl().progress(src)
    }

    pub fn progress_indeterminate(&mut self) -> TemplateNodeId {
        self.tpl().progress_indeterminate()
    }

    pub fn slider(
        &mut self,
        min: f64,
        max: f64,
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        self.tpl().slider(min, max, src)
    }

    pub fn range(
        &mut self,
        min: f64,
        max: f64,
        low: impl Into<TplSource<F64Kind>>,
        high: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        self.tpl().range(min, max, low, high)
    }

    pub fn min_gap(&mut self, node: TemplateNodeId, gap: f64) {
        self.tpl().min_gap(node, gap)
    }

    pub fn low_label(&mut self, node: TemplateNodeId, label: impl Into<TplSource<StrKind>>) {
        self.tpl().low_label(node, label)
    }

    pub fn high_label(&mut self, node: TemplateNodeId, label: impl Into<TplSource<StrKind>>) {
        self.tpl().high_label(node, label)
    }

    pub fn format(&mut self, node: TemplateNodeId, format: crate::fmt::NumberFormat) {
        self.tpl().format(node, format)
    }

    pub fn step(&mut self, node: TemplateNodeId, step: f64) {
        self.tpl().step(node, step)
    }

    pub fn min(&mut self, node: TemplateNodeId, min: f64) {
        self.tpl().min(node, min)
    }

    pub fn max(&mut self, node: TemplateNodeId, max: f64) {
        self.tpl().max(node, max)
    }

    pub fn alpha(&mut self, node: TemplateNodeId, on: bool) {
        self.tpl().alpha(node, on)
    }

    pub fn tick_spacing(&mut self, node: TemplateNodeId, spacing: f64) {
        self.tpl().tick_spacing(node, spacing)
    }

    pub fn select(
        &mut self,
        options: &[&str],
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        self.tpl().select(options, src)
    }

    pub fn radio(
        &mut self,
        options: &[&str],
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        self.tpl().radio(options, src)
    }

    pub fn segmented(
        &mut self,
        segments: &[&str],
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        self.tpl().segmented(segments, src)
    }

    pub fn segmented_symbols(
        &mut self,
        segments: &[(&str, crate::Symbol)],
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        self.tpl().segmented_symbols(segments, src)
    }

    pub fn image(&mut self, src: impl Into<TplSource<BlobKind>>) -> TemplateNodeId {
        self.tpl().image(src)
    }

    pub fn icon(&mut self, src: impl Into<TplSource<SymbolKind>>) -> TemplateNodeId {
        self.tpl().icon(src)
    }

    pub fn canvas(&mut self, viewbox: Viewbox, body: impl FnOnce(&mut Draw)) -> TemplateNodeId {
        self.tpl().canvas(viewbox, body)
    }

    pub fn a11y_id(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.tpl().a11y_id(node, src)
    }

    pub fn a11y_label(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.tpl().a11y_label(node, src)
    }

    pub fn help(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.tpl().help(node, src)
    }

    pub fn placeholder(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.tpl().placeholder(node, src)
    }

    pub fn href(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.tpl().href(node, src)
    }

    pub fn fill(&mut self, node: TemplateNodeId, on: bool) {
        self.tpl().fill(node, on)
    }

    pub fn align(&mut self, node: TemplateNodeId, align: Align) {
        self.tpl().align(node, align)
    }

    pub fn filled(&mut self, node: TemplateNodeId, tint: Tint) {
        self.tpl().filled(node, tint)
    }

    pub fn ground_gradient(&mut self, node: TemplateNodeId, src: impl Into<TplSource<ColorKind>>) {
        self.tpl().ground_gradient(node, src)
    }

    pub fn filled_color(&mut self, node: TemplateNodeId, src: impl Into<TplSource<ColorKind>>) {
        self.tpl().filled_color(node, src)
    }

    pub fn ground_image(&mut self, node: TemplateNodeId, src: impl Into<TplSource<BlobKind>>) {
        self.tpl().ground_image(node, src)
    }

    pub fn shape(&mut self, node: TemplateNodeId, shape: Shape) {
        self.tpl().shape(node, shape)
    }

    pub fn place(&mut self, node: TemplateNodeId, place: Place) {
        self.tpl().place(node, place)
    }

    pub fn tint(&mut self, node: TemplateNodeId, src: impl Into<TplSource<TintKind>>) {
        self.tpl().tint(node, src)
    }

    pub fn max_lines(&mut self, node: TemplateNodeId, lines: u32) {
        self.tpl().max_lines(node, lines)
    }

    pub fn monospaced(&mut self, node: TemplateNodeId, on: bool) {
        self.tpl().monospaced(node, on)
    }

    pub fn family(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.tpl().family(node, src)
    }

    pub fn text_scale(&mut self, node: TemplateNodeId, scale: f64) {
        self.tpl().text_scale(node, scale)
    }

    pub fn font_weight(&mut self, node: TemplateNodeId, weight: u16) {
        self.tpl().font_weight(node, weight)
    }

    pub fn font_italic(&mut self, node: TemplateNodeId, on: bool) {
        self.tpl().font_italic(node, on)
    }

    pub fn font_width(&mut self, node: TemplateNodeId, width: u8) {
        self.tpl().font_width(node, width)
    }

    pub fn selected(&mut self, node: TemplateNodeId, src: impl Into<TplSource<BoolKind>>) {
        self.tpl().selected(node, src)
    }

    pub fn hidden(&mut self, node: TemplateNodeId, src: impl Into<TplSource<BoolKind>>) {
        self.tpl().hidden(node, src)
    }

    pub fn on_activate<M: 'static>(
        &mut self,
        node: TemplateNodeId,
        msgs: &Messages<M>,
        f: impl Fn(Path) -> M + 'static,
    ) {
        self.tpl().on_activate(node, msgs, f)
    }

    pub fn on_select<M: 'static>(
        &mut self,
        node: TemplateNodeId,
        msgs: &Messages<M>,
        f: impl Fn(Path) -> M + 'static,
    ) {
        self.tpl().on_select(node, msgs, f)
    }

    pub fn max_width(&mut self, node: TemplateNodeId, points: f64) {
        self.tpl().max_width(node, points)
    }

    pub fn fit(&mut self, node: TemplateNodeId, fit: crate::protocol::Fit) {
        self.tpl().fit(node, fit)
    }

    pub fn phase(&mut self, node: TemplateNodeId, src: impl Into<TplSource<ImagePhaseKind>>) {
        self.tpl().phase(node, src)
    }

    pub fn content_type(&mut self, node: TemplateNodeId, content: crate::protocol::ContentType) {
        self.tpl().content_type(node, content)
    }

    pub fn revealed(&mut self, node: TemplateNodeId, src: impl Into<TplSource<BoolKind>>) {
        self.tpl().revealed(node, src)
    }

    pub fn revealable(&mut self, node: TemplateNodeId) {
        self.tpl().revealable(node)
    }

    pub fn aspect(&mut self, node: TemplateNodeId, width: i32, height: i32) {
        self.tpl().aspect(node, width, height)
    }

    pub fn max_height(&mut self, node: TemplateNodeId, points: f64) {
        self.tpl().max_height(node, points)
    }

    pub fn columns_auto(&mut self, node: TemplateNodeId, min_width: f64) {
        self.tpl().columns_auto(node, min_width)
    }

    pub fn wrap(&mut self, node: TemplateNodeId, on: bool) {
        self.tpl().wrap(node, on)
    }

    pub fn submits(&mut self, node: TemplateNodeId) {
        self.tpl().submits(node)
    }

    pub fn a11y_hint(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.tpl().a11y_hint(node, src)
    }

    pub fn accepts(&mut self, node: TemplateNodeId, kinds: &[crate::Accepts<'_>]) {
        self.tpl().accepts(node, kinds)
    }

    pub fn draggable(&mut self, node: TemplateNodeId) -> TplDragRef<'_, 'b> {
        TplDragRef {
            tx: self.tx.as_deref_mut().expect("a row's transaction is open until the row ends"),
            node,
            clip: crate::protocol::Clip::default(),
            text_field: None,
            html_field: None,
            image_field: None,
            custom_fields: Vec::new(),
            operations: 0,
        }
    }

    pub fn drop_target(&mut self, node: TemplateNodeId, ops: &[Op]) {
        self.tpl().drop_target(node, ops)
    }

    pub fn role(&mut self, node: TemplateNodeId, role: crate::Role) {
        self.tpl().role(node, role)
    }

    pub fn inset(&mut self, node: TemplateNodeId, pad: impl Into<Inset>) {
        self.tpl().inset(node, pad)
    }

    pub fn grow(&mut self, node: TemplateNodeId, weight: f64) {
        self.tpl().grow(node, weight)
    }

    // Forwarded because a ROW TRACE legitimately anchors context menus.
    // context_menu left tpl-surfaces.py's NOT_FORWARDED set in the same
    // change, so the pair is HELD level rather than merely level;
    // context_attach (the raw item-id/node floor) stays excluded.
    pub fn context_menu(&mut self, node: TemplateNodeId, catalog: ContextCatalog) {
        self.tpl().context_menu(node, catalog)
    }

    pub fn context_label(&mut self, node: TemplateNodeId, item: MenuItemId, field: Field<StrKind>) {
        self.tpl().context_label(node, item, field)
    }
}

impl Drop for Row<'_, '_> {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            tx.parents.pop();
            tx.ctx.open_fors.borrow_mut().pop();
            tx.ops.push(TxOp::TemplateEnd);
            if self.parent != 0 {
                tx.ops.push(TxOp::AddChild {
                    parent: WidgetId(self.parent),
                    child: WidgetId(self.for_id),
                });
            }
            // After TemplateEnd, so the core can hold the row template
            // to the declared arity the moment this arrives.
            if let Some((titles, sort)) = self.columns.take() {
                // Path empty: a live For's flat bar, or a nested For's
                // TEMPLATE-SCOPED bar (every copy) — the core tells the
                // two apart by the id's zone (docs/tables-plan.md,
                // dynamic tables).
                tx.ops.push(TxOp::SetColumnHeaders {
                    widget: WidgetId(self.for_id),
                    sorted: sort.sorted,
                    direction: sort.direction,
                    path: Vec::new(),
                    titles,
                });
            }
        }
    }
}

/// The Msg tier: a compile-total eliminator over the app's event
/// vocabulary. The guest declares its meaning enum, registers each
/// widget's mapping beside the widget, and folds one exhaustive match.
/// The registry converts runtime identity into the enum's tag, so the loop
/// needs no guards; a declared variant no widget produces trips rustc's
/// dead_code lint. Unmapped occurrences fold into nothing; Shutdown ends
/// the stream. The raw loop over `ctx.next()` stays the floor.
pub struct Messages<M> {
    // Two tables, though the ids no longer collide: the wire routes by
    // path_len, not by number (wire.rs, the click-tag block).
    /// EVERY registration on an id, newest first at dispatch: a widget
    /// is legitimately a drag source AND a drop target, and a stamped row
    /// answers its drop and its drag_ended through two registrations on
    /// one template node (docs/dnd-plan.md §4). Two registrations for
    /// the same occurrence keep the last-wins rule, since the newest is
    /// asked first.
    widgets: RefCell<HashMap<u64, Vec<Mapper<M>>>>,
    nodes: RefCell<HashMap<u64, Vec<Mapper<M>>>>,
    /// N12's helpers on a template image: EVERY one runs for each of its
    /// image_needed and image_released, before and whatever the mapping
    /// (docs/network-images-plan.md).
    #[allow(clippy::type_complexity)]
    image_feeds: RefCell<HashMap<u64, Vec<Box<dyn Fn(&AppCtx, &Occurrence)>>>>,
    // Menu items are their own id space — their own table ("two
    // tables, always" is N tables by now, still always).
    menu_items: RefCell<HashMap<u64, Mapper<M>>>,
    // Window lifecycle: one handler each, receiving the window id —
    // close events are app-global grammar, not per-widget wiring.
    close_requested: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    window_closed: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    back_requested: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    entry_popped: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    dismiss_requested: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    sheet_dismissed: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    section_selected: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    document_selected: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    document_close_requested: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    document_closed: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    document_moved: RefCell<HashMap<u64, Box<dyn Fn(WindowId, u32) -> M>>>,
    documents_detached: RefCell<HashMap<u64, Box<dyn Fn(WindowId, Vec<WindowId>) -> M>>>,
    documents_close_requested: RefCell<HashMap<u64, Box<dyn Fn(Vec<WindowId>) -> M>>>,
    new_document_requested: RefCell<HashMap<u64, Box<dyn Fn() -> M>>>,
    fullscreen_changed: RefCell<HashMap<u64, Box<dyn Fn(bool) -> M>>>,
    alerts: RefCell<HashMap<u64, Box<dyn Fn(AlertChoice) -> M>>>,
    notifications: RefCell<HashMap<u64, Box<dyn Fn(crate::protocol::NotificationOutcome) -> M>>>,
    toasts: RefCell<HashMap<u64, Box<dyn Fn(crate::protocol::ToastOutcome) -> M>>>,
    /// PROCESS-LEVEL and persistent (docs/tasks-s9-plan.md R1): a process
    /// the platform started on a tap never called show, so no one-shot
    /// registration for that id can exist.
    #[allow(clippy::type_complexity)]
    notification_activation: RefCell<
        Option<
            Box<
                dyn Fn(
                    crate::protocol::NotificationId,
                    crate::protocol::NotificationOutcome,
                ) -> M,
            >,
        >,
    >,
    /// PROCESS-LEVEL like notification_activation: a leftover backup
    /// arrives before the app could have asked for anything.
    backup_left: RefCell<Option<Box<dyn Fn(crate::protocol::LeftoverBackup) -> M>>>,
    /// Per-dialog, one-shot like an alert: the registration retires with
    /// the one result, so no guest ever inspects a dialog id.
    dialogs: RefCell<HashMap<u64, Box<dyn Fn(Vec<crate::protocol::PickedFile>) -> M>>>,
    /// Per-read, one-shot like a dialog. `None` is the universal no —
    /// denied, unfocused, empty, or nothing the request accepted — and
    /// the guest is not told which, because no platform says.
    clip_reads: RefCell<
        HashMap<u64, Box<dyn Fn(Option<crate::protocol::Representation>) -> M>>,
    >,
    /// Per-window and PERSISTENT — the on_section_selected shape, not
    /// the one-shot request shape: a window's history is walked as many
    /// times as the user likes, and the ledger is per window.
    undone: RefCell<HashMap<u64, Box<dyn Fn(String, crate::protocol::UndoDelta) -> M>>>,
    redone: RefCell<HashMap<u64, Box<dyn Fn(String, crate::protocol::UndoDelta) -> M>>>,
    /// Per-route and PERSISTENT (docs/app-links-plan.md L2): the process
    /// receives every link whether it was running or was started by one,
    /// and a route never retires. Keyed by the route id the core matched.
    links: RefCell<HashMap<u64, Box<dyn Fn(&LinkParams) -> M>>>,
    /// Per player, every registration, the widgets' newest-first rule.
    players: RefCell<HashMap<u64, Vec<Mapper<M>>>>,
    /// PROCESS-LEVEL: the app's one session (docs/media-plan.md §5).
    #[allow(clippy::type_complexity)]
    session: RefCell<Option<Box<dyn Fn(crate::protocol::SessionAction) -> M>>>,
    /// Per read and per image load, one-shot: a read's registrations retire
    /// with its reader_done, a load's with its image_loaded.
    reads: RefCell<HashMap<u64, Vec<Mapper<M>>>>,
    image_loads: RefCell<HashMap<u64, Vec<Mapper<M>>>>,
    /// docs/capture-plan.md: per capture, and the process-level permission
    /// and device-list handlers.
    captures: RefCell<HashMap<u64, Vec<Mapper<M>>>>,
    #[allow(clippy::type_complexity)]
    permission: RefCell<Option<Box<dyn Fn(crate::protocol::CaptureKind, crate::protocol::Permission) -> M>>>,
    #[allow(clippy::type_complexity)]
    capture_devices: RefCell<Option<Box<dyn Fn(&[crate::protocol::CaptureDevice]) -> M>>>,
    /// docs/capture-plan.md §5: per voice output.
    voices: RefCell<HashMap<u64, Vec<Mapper<M>>>>,
    #[allow(clippy::type_complexity)]
    font_families: RefCell<Option<Box<dyn Fn(&[String]) -> M>>>,
    #[allow(clippy::type_complexity)]
    font_faces: RefCell<Option<Box<dyn Fn(&str, &[crate::protocol::NamedFace]) -> M>>>,
    #[allow(clippy::type_complexity)]
    font_dialogs: RefCell<HashMap<u64, Box<dyn Fn(Option<crate::protocol::FontChoice>) -> M>>>,
    /// THE CANVAS'S DRAWING-AS-A-FUNCTION-OF-SIZE (docs/canvas-plan.md
    /// §3.2.1). Not a Mapper: these produce a DRAWING, not a message, so
    /// [`Messages::next`] answers them itself and keeps looping rather
    /// than handing the guest an occurrence to re-declare from. The
    /// second argument is the frame's time in seconds, 0 for a plain
    /// redraw.
    #[allow(clippy::type_complexity)]
    draws: RefCell<HashMap<u64, (u32, Box<dyn Fn(&mut Draw, Viewbox, f64)>)>>,
}

type Mapper<M> = Box<dyn Fn(&Occurrence) -> Option<M>>;

/// A notification result nobody claimed (docs/tasks-s9-plan.md R1). ONE
/// WRITE, like gtk.rs's kaya_diag: an eprintln issues a write per format
/// fragment and another thread's line lands inside it. The other eight
/// bindings print this sentence with their own registrar's name in the
/// parentheses.
fn notification_dropped(
    notification: crate::protocol::NotificationId,
    outcome: crate::protocol::NotificationOutcome,
) {
    use std::io::Write as _;
    let outcome = match outcome {
        crate::protocol::NotificationOutcome::Activated => "activated",
        crate::protocol::NotificationOutcome::Refused => "refused",
        crate::protocol::NotificationOutcome::Replied(_) => "replied",
    };
    let line = format!(
        "kaya: notification {} outcome {outcome} reached no handler — none was \
bound at the show and no process-level handler is registered \
(Messages::on_notification_activation)\n",
        notification.0
    );
    let _ = std::io::stderr().write_all(line.as_bytes());
}

/// A leftover backup with no handler (docs/rich-document-plan.md RD15 B):
/// one stderr write, and the backup stays for the next launch. The other
/// eight bindings print this sentence with their own registrar's name.
fn backup_dropped(name: &str) {
    use std::io::Write as _;
    let line = format!(
        "kaya: a save of {name} did not finish and left a backup, and no handler \
is registered (Messages::on_backup_left); it stays for the next launch\n"
    );
    let _ = std::io::stderr().write_all(line.as_bytes());
}

/// A link the CORE matched that reached no handler here — unreachable in
/// normal use, since a route exists only because `Messages::link`
/// registered one, and the other eight bindings print this sentence with
/// their own registrar's name. Route 0 is the core's to announce.
fn link_unhandled(url: &str, route: u64) {
    use std::io::Write as _;
    let line = format!(
        "kaya: link {url} matched route {route} and reached no handler — none is \
registered for it (Messages::link)\n"
    );
    let _ = std::io::stderr().write_all(line.as_bytes());
}

/// A matched link's params: the pattern's captures, then the query's own
/// pairs, a capture winning a name clash (docs/app-links-plan.md §4). The
/// URL itself is not re-parsed here — the core matched it once.
pub struct LinkParams {
    url: String,
    pairs: Vec<(String, String)>,
}

impl LinkParams {
    /// The value the pattern or the query gave this name, or `None`.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The URL as the platform delivered it — validate every parameter
    /// against your own model, which is Apple's own guidance and the
    /// reason kaya hands the string over unchanged.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Every name the link carried, captures first, in the order the core
    /// built them.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.pairs.iter().map(|(n, v)| (n.as_str(), v.as_str()))
    }
}

/// Route declarations waiting for a transaction to ride
/// (docs/app-links-plan.md §4). [`Messages::link`] is not a wire call —
/// the declaration is one — so it parks the record here and the next
/// [`Tx::commit`] carries it. THE APP THREAD IS ONE THREAD, so the only
/// contention is a Poster's, which also commits on the app thread.
static PENDING_ROUTES: Mutex<Vec<crate::protocol::TxOp>> = Mutex::new(Vec::new());
static NEXT_ROUTE: AtomicU64 = AtomicU64::new(1);

/// Drained by [`Tx::commit`], HEAD-FIRST: the core declares the routes
/// before it applies anything else in the batch, and its end-of-batch
/// flush then matches whatever link started the process.
fn take_pending_routes() -> Vec<crate::protocol::TxOp> {
    let mut pending = PENDING_ROUTES.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut *pending)
}

impl<M> Default for Messages<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M> Messages<M> {
    pub fn new() -> Self {
        Messages {
            widgets: RefCell::new(HashMap::new()),
            nodes: RefCell::new(HashMap::new()),
            image_feeds: RefCell::new(HashMap::new()),
            menu_items: RefCell::new(HashMap::new()),
            close_requested: RefCell::new(HashMap::new()),
            window_closed: RefCell::new(HashMap::new()),
            back_requested: RefCell::new(HashMap::new()),
            entry_popped: RefCell::new(HashMap::new()),
            dismiss_requested: RefCell::new(HashMap::new()),
            sheet_dismissed: RefCell::new(HashMap::new()),
            section_selected: RefCell::new(HashMap::new()),
            document_selected: RefCell::new(HashMap::new()),
            document_close_requested: RefCell::new(HashMap::new()),
            document_closed: RefCell::new(HashMap::new()),
            document_moved: RefCell::new(HashMap::new()),
            documents_detached: RefCell::new(HashMap::new()),
            documents_close_requested: RefCell::new(HashMap::new()),
            new_document_requested: RefCell::new(HashMap::new()),
            fullscreen_changed: RefCell::new(HashMap::new()),
            alerts: RefCell::new(HashMap::new()),
            notifications: RefCell::new(HashMap::new()),
            toasts: RefCell::new(HashMap::new()),
            notification_activation: RefCell::new(None),
            backup_left: RefCell::new(None),
            dialogs: RefCell::new(HashMap::new()),
            clip_reads: RefCell::new(HashMap::new()),
            undone: RefCell::new(HashMap::new()),
            redone: RefCell::new(HashMap::new()),
            links: RefCell::new(HashMap::new()),
            draws: RefCell::new(HashMap::new()),
            players: RefCell::new(HashMap::new()),
            session: RefCell::new(None),
            reads: RefCell::new(HashMap::new()),
            image_loads: RefCell::new(HashMap::new()),
            captures: RefCell::new(HashMap::new()),
            permission: RefCell::new(None),
            capture_devices: RefCell::new(None),
            voices: RefCell::new(HashMap::new()),
            font_families: RefCell::new(None),
            font_faces: RefCell::new(None),
            font_dialogs: RefCell::new(HashMap::new()),
        }
    }

    /// The installed font families, answering [`Tx::list_font_families`]:
    /// unique, in code-point order, the names [`Tx::family`] takes
    /// (docs/code-surface-plan.md M3).
    pub fn on_font_families(&self, f: impl Fn(&[String]) -> M + 'static) {
        *self.font_families.borrow_mut() = Some(Box::new(f));
    }

    /// One family's faces, answering [`Tx::list_font_faces`]: the family
    /// asked for and its faces, sorted by weight, then upright first, then
    /// width; none when the family is not installed (docs/font-picker-plan.md §4.4).
    pub fn on_font_faces(&self, f: impl Fn(&str, &[crate::protocol::NamedFace]) -> M + 'static) {
        *self.font_faces.borrow_mut() = Some(Box::new(f));
    }

    /// Bind the one-shot result handler to a font-picker request; cancel
    /// arrives as `None` (docs/font-picker-plan.md §4.2).
    pub fn on_font_chosen(
        &self,
        dialog: crate::protocol::FileDialogId,
        f: impl Fn(Option<crate::protocol::FontChoice>) -> M + 'static,
    ) {
        self.font_dialogs.borrow_mut().insert(dialog.0, Box::new(f));
    }

    /// The registration half of [`Widget::on_draw`] and
    /// [`Widget::on_tick`]. NOT PUBLIC on purpose: registering the
    /// closure and declaring the policy on the wire are ONE act — a
    /// guest that could do the first without the second would have a
    /// handler nothing ever calls, which is the "one more thing to keep
    /// consistent" the ruling refused (docs/canvas-plan.md §3.2.1).
    fn register_draw(
        &self,
        canvas: WidgetId,
        policy: u32,
        f: Box<dyn Fn(&mut Draw, Viewbox, f64)>,
    ) {
        self.draws.borrow_mut().insert(canvas.0, (policy, f));
    }

    /// An activation means this message; private, because the container
    /// must be declared activatable in the same act ([`Widget::on_activate`]).
    fn register_activate(&self, w: WidgetId, msg: M)
    where
        M: Clone + 'static,
    {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::Activated { .. } => Some(msg.clone()),
                _ => None,
            }),
        );
    }

    fn register_activate_node(&self, n: TemplateNodeId, f: impl Fn(Path) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceActivated { path, .. } => Some(f(path.clone())),
                _ => None,
            }),
        );
    }

    fn register_select(&self, w: WidgetId, msg: M)
    where
        M: Clone + 'static,
    {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::SelectionChanged { .. } => Some(msg.clone()),
                _ => None,
            }),
        );
    }

    fn register_select_node(&self, n: TemplateNodeId, f: impl Fn(Path) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceSelectionChanged { path, .. } => Some(f(path.clone())),
                _ => None,
            }),
        );
    }

    /// A click means this message (cloned per fire).
    pub fn on_click(&self, w: WidgetId, msg: M)
    where
        M: Clone + 'static,
    {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::ButtonClicked { .. } => Some(msg.clone()),
                _ => None,
            }),
        );
    }

    /// A column-header click on a table maps through `f`, which takes
    /// the 0-based column index. A REQUEST: the guest reorders its
    /// collection by key and re-declares the header with the new
    /// indicator (docs/tables-plan.md).
    pub fn on_sort(&self, w: WidgetId, f: impl Fn(u32) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::SortRequested { column, .. } => Some(f(*column)),
                _ => None,
            }),
        );
    }

    pub fn on_sort_node(&self, n: TemplateNodeId, f: impl Fn(Path, u32) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceSortRequested { path, column, .. } => {
                    Some(f(path.clone(), *column))
                }
                _ => None,
            }),
        );
    }

    /// An edit maps through `f` — an enum tuple constructor fits:
    /// `msgs.on_change(field, Msg::Draft)`.
    pub fn on_change(&self, w: WidgetId, f: impl Fn(String) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::TextChanged { text, .. } => Some(f(text.clone())),
                _ => None,
            }),
        );
    }

    /// The field's text when the user SUBMITTED it — Return in an entry or
    /// a search field, the send gesture on a `submits` textarea
    /// (docs/submit-plan.md S1); `on_change` has already carried every edit.
    pub fn on_submit(&self, w: WidgetId, f: impl Fn(String) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::Submitted { text, .. } => Some(f(text.clone())),
                _ => None,
            }),
        );
    }

    /// One addressed user edit of a `rich` textarea; `on_change` still fires
    /// beside it (docs/rich-text-plan.md R1).
    pub fn on_edit(&self, w: WidgetId, f: impl Fn(Edit) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::TextEdited { range, inserted, runs, source, .. } => Some(f(Edit {
                    start: range.start,
                    end: range.stop,
                    inserted: inserted.clone(),
                    runs: runs.clone(),
                    source: Some(EditSource::from_wire(*source).unwrap_or_else(|| {
                        panic!("kaya: text_edited carries edit source {source}, which this build does not know")
                    })),
                })),
                _ => None,
            }),
        );
    }

    /// The user formatted a range; a format over a collapsed caret is pending
    /// state and arrives as the next edit's runs, never here.
    pub fn on_format(&self, w: WidgetId, f: impl Fn(Format) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::TextFormatted { range, name, value, .. } => Some(f(Format {
                    start: range.start,
                    end: range.stop,
                    name: name.clone(),
                    value: value.clone(),
                })),
                _ => None,
            }),
        );
    }

    /// Where a `rich` textarea's selection is and what holds over it, sent
    /// whenever either changes (docs/phone-format-plan.md §3).
    pub fn on_selection(&self, w: WidgetId, f: impl Fn(Selection) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::TextSelected { range, attrs, .. } => Some(f(Selection::of(range, attrs))),
                _ => None,
            }),
        );
    }

    pub fn on_toggle(&self, w: WidgetId, f: impl Fn(bool) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::Toggled { checked, .. } => Some(f(*checked)),
                _ => None,
            }),
        );
    }

    pub fn on_value(&self, w: WidgetId, f: impl Fn(f64) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::ValueChanged { value, .. } => Some(f(*value)),
                _ => None,
            }),
        );
    }

    /// The value a slider gesture SETTLED ON — once per release or key
    /// move, after that gesture's `on_value` moves (docs/slider-plan.md S2).
    pub fn on_commit(&self, w: WidgetId, f: impl Fn(f64) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::ValueCommitted { value, .. } => Some(f(*value)),
                _ => None,
            }),
        );
    }

    /// A range's thumbs moving, both values (docs/range-plan.md §2).
    pub fn on_range(&self, w: WidgetId, f: impl Fn(f64, f64) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::RangeChanged { low, high, .. } => Some(f(*low, *high)),
                _ => None,
            }),
        );
    }

    /// The pair a range gesture SETTLED ON, once per gesture (§3 rule 3).
    pub fn on_range_commit(&self, w: WidgetId, f: impl Fn(f64, f64) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::RangeCommitted { low, high, .. } => Some(f(*low, *high)),
                _ => None,
            }),
        );
    }

    /// A date picker's committed picks (docs/datetime-plan.md D7).
    pub fn on_date(&self, w: WidgetId, f: impl Fn(crate::Date) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::DateChanged { date, .. } => Some(f(*date)),
                _ => None,
            }),
        );
    }

    /// A time picker's committed picks.
    pub fn on_time(&self, w: WidgetId, f: impl Fn(crate::Time) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::TimeChanged { time, .. } => Some(f(*time)),
                _ => None,
            }),
        );
    }

    /// A colour picker's settled choices (docs/color-picker-plan.md §3).
    pub fn on_color(&self, w: WidgetId, f: impl Fn(crate::Color) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::ColorChanged { color, .. } => Some(f(*color)),
                _ => None,
            }),
        );
    }

    /// A select's picks: the new 0-based option index. Rides the
    /// value_changed record (the index travels as f64), so this is
    /// on_value with the index reading.
    pub fn on_select(&self, w: WidgetId, f: impl Fn(usize) -> M + 'static) {
        self.on_value(w, move |v| f(v as usize));
    }

    /// The template flavors: stamped-copy occurrences carry the key
    /// path naming the copy, outermost first.
    pub fn on_click_node(&self, n: TemplateNodeId, f: impl Fn(Path) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceButtonClicked { path, .. } => Some(f(path.clone())),
                _ => None,
            }),
        );
    }

    pub fn on_change_node(&self, n: TemplateNodeId, f: impl Fn(Path, String) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceTextChanged { path, text, .. } => {
                    Some(f(path.clone(), text.clone()))
                }
                _ => None,
            }),
        );
    }

    /// A stamped field's submit, keys first (docs/submit-plan.md S7).
    pub fn on_submit_node(&self, n: TemplateNodeId, f: impl Fn(Path, String) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceSubmitted { path, text, .. } => {
                    Some(f(path.clone(), text.clone()))
                }
                _ => None,
            }),
        );
    }

    /// A stamped rich copy's edit, with its row's key path — the live
    /// `on_edit` one zone over (docs/rich-text-plan.md §19); the row's
    /// Document field has already taken the edit when this fires.
    pub fn on_edit_node(&self, n: TemplateNodeId, f: impl Fn(Path, Edit) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceTextEdited { path, range, inserted, runs, source, .. } => {
                    Some(f(path.clone(), Edit {
                        start: range.start,
                        end: range.stop,
                        inserted: inserted.clone(),
                        runs: runs.clone(),
                        source: Some(EditSource::from_wire(*source).unwrap_or_else(|| {
                            panic!("kaya: text_edited carries edit source {source}, which this build does not know")
                        })),
                    }))
                }
                _ => None,
            }),
        );
    }

    pub fn on_format_node(&self, n: TemplateNodeId, f: impl Fn(Path, Format) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceTextFormatted { path, range, name, value, .. } => {
                    Some(f(path.clone(), Format {
                        start: range.start,
                        end: range.stop,
                        name: name.clone(),
                        value: value.clone(),
                    }))
                }
                _ => None,
            }),
        );
    }

    /// `on_selection` for a stamped rich copy, with its row's key path.
    pub fn on_selection_node(&self, n: TemplateNodeId, f: impl Fn(Path, Selection) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceTextSelected { path, range, attrs, .. } => {
                    Some(f(path.clone(), Selection::of(range, attrs)))
                }
                _ => None,
            }),
        );
    }

    /// A row's loading image was realized with no source: fetch it
    /// (docs/network-images-plan.md N8).
    pub fn on_needed_node(&self, n: TemplateNodeId, f: impl Fn(Path) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::ImageNeeded { path, .. } => Some(f(path.clone())),
                _ => None,
            }),
        );
    }

    /// The copy image_needed was sent for went while still loading: a fetch
    /// for it may stop (docs/network-images-plan.md N8).
    pub fn on_released_node(&self, n: TemplateNodeId, f: impl Fn(Path) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::ImageReleased { path, .. } => Some(f(path.clone())),
                _ => None,
            }),
        );
    }

    pub fn on_toggle_node(&self, n: TemplateNodeId, f: impl Fn(Path, bool) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceToggled { path, checked, .. } => {
                    Some(f(path.clone(), *checked))
                }
                _ => None,
            }),
        );
    }

    pub fn on_value_node(&self, n: TemplateNodeId, f: impl Fn(Path, f64) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceValueChanged { path, value, .. } => {
                    Some(f(path.clone(), *value))
                }
                _ => None,
            }),
        );
    }

    /// A stamped slider's settled value, keys first (docs/slider-plan.md S2).
    pub fn on_commit_node(&self, n: TemplateNodeId, f: impl Fn(Path, f64) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceValueCommitted { path, value, .. } => {
                    Some(f(path.clone(), *value))
                }
                _ => None,
            }),
        );
    }

    /// A stamped range's moves, keys first.
    pub fn on_range_node(&self, n: TemplateNodeId, f: impl Fn(Path, f64, f64) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceRangeChanged { path, low, high, .. } => {
                    Some(f(path.clone(), *low, *high))
                }
                _ => None,
            }),
        );
    }

    /// A stamped range's settled pair, keys first.
    pub fn on_range_commit_node(&self, n: TemplateNodeId, f: impl Fn(Path, f64, f64) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceRangeCommitted { path, low, high, .. } => {
                    Some(f(path.clone(), *low, *high))
                }
                _ => None,
            }),
        );
    }

    /// A stamped date picker's committed pick, keys first.
    pub fn on_date_node(&self, n: TemplateNodeId, f: impl Fn(Path, crate::Date) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceDateChanged { path, date, .. } => {
                    Some(f(path.clone(), *date))
                }
                _ => None,
            }),
        );
    }

    pub fn on_time_node(&self, n: TemplateNodeId, f: impl Fn(Path, crate::Time) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceTimeChanged { path, time, .. } => {
                    Some(f(path.clone(), *time))
                }
                _ => None,
            }),
        );
    }

    /// A stamped colour picker's settled choice, keys first.
    pub fn on_color_node(&self, n: TemplateNodeId, f: impl Fn(Path, crate::Color) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceColorChanged { path, color, .. } => {
                    Some(f(path.clone(), *color))
                }
                _ => None,
            }),
        );
    }

    /// A stamped copy's paste, with the copy's key path — the node flavor
    /// of [`Self::on_paste`] (docs/tpl-props-plan.md §1). Fires only for
    /// copies whose template declared what it accepts (`Tpl::accepts`).
    pub fn on_paste_node(
        &self,
        n: TemplateNodeId,
        f: impl Fn(Path, crate::protocol::Representation) -> M + 'static,
    ) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstancePasted { path, clip, .. } => {
                    Some(f(path.clone(), clip.clone()))
                }
                _ => None,
            }),
        );
    }

    /// A menu action's activation means this message. The action's click
    /// and its shortcut are ONE occurrence on one dispatch path, so this
    /// handler covers both.
    pub fn on_menu_item(&self, item: MenuItemId, msg: M)
    where
        M: Clone + 'static,
    {
        self.menu_items.borrow_mut().insert(
            item.0,
            Box::new(move |occ| match occ {
                Occurrence::MenuActivated { .. } => Some(msg.clone()),
                _ => None,
            }),
        );
    }

    /// A menu toggle's user flips map through `f` with the new state.
    /// Programmatic `checked` writes are quiet (the Checkbox contract).
    pub fn on_menu_toggle(&self, item: MenuItemId, f: impl Fn(bool) -> M + 'static) {
        self.menu_items.borrow_mut().insert(
            item.0,
            Box::new(move |occ| match occ {
                Occurrence::MenuToggled { checked, .. } => Some(f(*checked)),
                _ => None,
            }),
        );
    }

    /// A menu radio group's user picks: the new 0-based option index,
    /// registered on the GROUP handle. Programmatic `value` writes are
    /// quiet.
    pub fn on_menu_select(&self, group: MenuItemId, f: impl Fn(usize) -> M + 'static) {
        self.menu_items.borrow_mut().insert(
            group.0,
            Box::new(move |occ| match occ {
                Occurrence::MenuValueChanged { index, .. } => Some(f(*index as usize)),
                _ => None,
            }),
        );
    }

    /// The Tpl-zone flavor of [`Messages::on_menu_item`]: the occurrence
    /// carries the stamped copy's key path, outermost first — the keys ARE
    /// the noun the command acts on.
    pub fn on_menu_item_node(&self, item: MenuItemId, f: impl Fn(Path) -> M + 'static) {
        self.menu_items.borrow_mut().insert(
            item.0,
            Box::new(move |occ| match occ {
                Occurrence::InstanceMenuActivated { path, .. } => Some(f(path.clone())),
                _ => None,
            }),
        );
    }

    /// The Tpl-zone flavor of [`Messages::on_menu_toggle`]: the copy's
    /// key path plus the new state.
    pub fn on_menu_toggle_node(&self, item: MenuItemId, f: impl Fn(Path, bool) -> M + 'static) {
        self.menu_items.borrow_mut().insert(
            item.0,
            Box::new(move |occ| match occ {
                Occurrence::InstanceMenuToggled { path, checked, .. } => {
                    Some(f(path.clone(), *checked))
                }
                _ => None,
            }),
        );
    }

    /// The Tpl-zone flavor of [`Messages::on_menu_select`]: the copy's
    /// key path plus the new 0-based option index.
    pub fn on_menu_select_node(&self, group: MenuItemId, f: impl Fn(Path, usize) -> M + 'static) {
        self.menu_items.borrow_mut().insert(
            group.0,
            Box::new(move |occ| match occ {
                Occurrence::InstanceMenuValueChanged { path, index, .. } => {
                    Some(f(path.clone(), *index as usize))
                }
                _ => None,
            }),
        );
    }

    /// Bind the close-veto handler to ONE window (the veto class: nothing
    /// has closed; answer with destroy_window to agree). Fires per chrome
    /// close while veto_close is armed.
    pub fn on_close_requested(&self, window: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.close_requested
            .borrow_mut()
            .insert(window.0, Box::new(move || msg.clone()));
    }

    /// Bind the closed handler to ONE window: fires when the non-veto
    /// auxiliary is chrome-closed, and the registration retires with it —
    /// a window closes at most once (ids never reused).
    pub fn on_window_closed(&self, window: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.window_closed
            .borrow_mut()
            .insert(window.0, Box::new(move || msg.clone()));
    }

    /// Bind the back-veto handler to ONE entry: fires each time the user
    /// drives back on it while intercept_back is armed — nothing has
    /// popped; answer with pop_entry to agree.
    pub fn on_back_requested(&self, entry: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.back_requested
            .borrow_mut()
            .insert(entry.0, Box::new(move || msg.clone()));
    }

    /// Bind the popped handler to ONE entry: fires when the user's back
    /// affordance pops it natively (post-fact), and the registration
    /// retires with it. A programmatic pop_entry does not fire it.
    pub fn on_entry_popped(&self, entry: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.entry_popped
            .borrow_mut()
            .insert(entry.0, Box::new(move || msg.clone()));
    }

    /// Bind the dismiss-veto handler to ONE sheet: fires each time the
    /// user drives the cancel path on it while intercept_dismiss is
    /// armed — nothing has gone; answer with dismiss_sheet to agree.
    pub fn on_dismiss_requested(&self, sheet: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.dismiss_requested
            .borrow_mut()
            .insert(sheet.0, Box::new(move || msg.clone()));
    }

    /// Bind the dismissed handler to ONE sheet: fires when the user's
    /// cancel path closes it natively (post-fact), and the registration
    /// retires with it. A programmatic dismiss_sheet does not fire it.
    pub fn on_sheet_dismissed(&self, sheet: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.sheet_dismissed
            .borrow_mut()
            .insert(sheet.0, Box::new(move || msg.clone()));
    }

    /// Bind the selected handler to ONE section: fires each time the user
    /// switches TO it through the platform's switcher (post-fact). Not
    /// one-shot — sections never die.
    pub fn on_section_selected(&self, section: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.section_selected
            .borrow_mut()
            .insert(section.0, Box::new(move || msg.clone()));
    }

    /// Bind the selected handler to ONE document: fires each time the user
    /// makes it the active one (a tab, a window, a phone's row).
    pub fn on_document_selected(&self, document: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.document_selected
            .borrow_mut()
            .insert(document.0, Box::new(move || msg.clone()));
    }

    /// Bind the close-veto handler to ONE document: fires each time the user
    /// closes it while intercept_close is armed; answer with close_document
    /// to agree.
    pub fn on_document_close_requested(&self, document: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.document_close_requested
            .borrow_mut()
            .insert(document.0, Box::new(move || msg.clone()));
    }

    /// Bind the closed handler to ONE document: fires when the user closes
    /// it unarmed (post-fact), and every registration of the document
    /// retires with it.
    pub fn on_document_closed(&self, document: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.document_closed
            .borrow_mut()
            .insert(document.0, Box::new(move || msg.clone()));
    }

    /// Bind the moved handler to ONE document: the window holding it and
    /// its index there after the user's reorder or drag into another window.
    pub fn on_document_moved(&self, document: WindowId, f: impl Fn(WindowId, u32) -> M + 'static) {
        self.document_moved.borrow_mut().insert(document.0, Box::new(f));
    }

    /// Bind the tear-out handler to the window documents leave: the user
    /// moved these documents into a new window kaya made, whose id this
    /// hands you; declare its chrome and regions and bind its handlers
    /// (docs/doctabs-plan.md §1.2).
    pub fn on_documents_detached(
        &self,
        window: WindowId,
        f: impl Fn(WindowId, Vec<WindowId>) -> M + 'static,
    ) {
        self.documents_detached.borrow_mut().insert(window.0, Box::new(f));
    }

    /// Bind the window-close handler of a window with documents: the user
    /// closed a native window showing an armed document, and these are the
    /// documents it shows; close_document each one you agree to.
    pub fn on_documents_close_requested(
        &self,
        window: WindowId,
        f: impl Fn(Vec<WindowId>) -> M + 'static,
    ) {
        self.documents_close_requested.borrow_mut().insert(window.0, Box::new(f));
    }

    /// Bind the "+" handler to one window. The "+" is drawn only while the
    /// window's [`WindowRef::new_document`] is true.
    pub fn on_new_document(&self, window: WindowId, msg: M)
    where
        M: Clone + 'static,
    {
        self.new_document_requested
            .borrow_mut()
            .insert(window.0, Box::new(move || msg.clone()));
    }

    /// Bind the fullscreen handler to one window: fires with the new state
    /// each time the USER takes it into or out of fullscreen through the
    /// platform's own door (docs/fullscreen-plan.md). The app's own write
    /// of [`WindowProp::Fullscreen`] never echoes here.
    pub fn on_fullscreen_changed(&self, window: WindowId, f: impl Fn(bool) -> M + 'static) {
        self.fullscreen_changed.borrow_mut().insert(window.0, Box::new(f));
    }

    /// Bind the one-shot result handler to a REQUEST (the id
    /// [`AlertRef::show`] returned): an action index or Cancel. The
    /// registration retires with the result — correlation is the
    /// library's, never the guest's.
    pub fn on_alert(&self, alert: AlertId, f: impl Fn(AlertChoice) -> M + 'static) {
        self.alerts.borrow_mut().insert(alert.0, Box::new(f));
    }

    /// Bind the one-shot answer to a toast (the id [`ToastRef::show`]
    /// returned): `Action` or `Closed`. Retires with the answer; a
    /// dismissed toast answers nothing (docs/toast-plan.md T5).
    pub fn on_toast(
        &self,
        toast: crate::protocol::ToastId,
        f: impl Fn(crate::protocol::ToastOutcome) -> M + 'static,
    ) {
        self.toasts.borrow_mut().insert(toast.0, Box::new(f));
    }

    /// Bind the one-shot result handler to a notification (the id
    /// [`NotificationRef::show`] returned): activated, or refused. The
    /// registration retires with the result (docs/tasks-s3-plan.md N1).
    pub fn on_notification(
        &self,
        notification: crate::protocol::NotificationId,
        f: impl Fn(crate::protocol::NotificationOutcome) -> M + 'static,
    ) {
        self.notifications.borrow_mut().insert(notification.0, Box::new(f));
    }

    /// Bind the PROCESS-LEVEL activation handler (docs/tasks-s9-plan.md
    /// R1): the user opened a notification this process never posted,
    /// which is what a tap on a reminder after the app exited is. The
    /// per-id registration above wins where one exists; this is
    /// persistent, and the id is the app's own, so the app maps it back.
    pub fn on_notification_activation(
        &self,
        f: impl Fn(
            crate::protocol::NotificationId,
            crate::protocol::NotificationOutcome,
        ) -> M
        + 'static,
    ) {
        *self.notification_activation.borrow_mut() = Some(Box::new(f));
    }

    /// Bind the PROCESS-LEVEL leftover-backup handler
    /// (docs/rich-document-plan.md RD15 B): a safe save a crash interrupted
    /// left a backup this launch could not prove redundant, and the app
    /// answers [`crate::LeftoverBackup::restore`] or
    /// [`crate::LeftoverBackup::discard`], or nothing, which keeps it for
    /// the next launch. Register it before the app's first build. ANDROID
    /// ONLY: a rename cannot leave a backup, so on iOS and the desktops it
    /// never fires.
    pub fn on_backup_left(&self, f: impl Fn(crate::protocol::LeftoverBackup) -> M + 'static) {
        *self.backup_left.borrow_mut() = Some(Box::new(f));
    }

    /// Bind a handler to one app-link route (docs/app-links-plan.md L2);
    /// declare routes at startup, before or inside the app's first
    /// transaction.
    pub fn link(&self, pattern: &str, f: impl Fn(&LinkParams) -> M + 'static) {
        let route = NEXT_ROUTE.fetch_add(1, Ordering::Relaxed);
        self.links.borrow_mut().insert(route, Box::new(f));
        PENDING_ROUTES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(crate::protocol::TxOp::DeclareLinkRoute {
                route,
                pattern: pattern.to_owned(),
            });
    }

    /// Bind the one-shot result handler to a file-dialog request; cancel
    /// arrives as an empty list.
    pub fn on_files(
        &self,
        dialog: crate::protocol::FileDialogId,
        f: impl Fn(Vec<crate::protocol::PickedFile>) -> M + 'static,
    ) {
        self.dialogs.borrow_mut().insert(dialog.0, Box::new(f));
    }

    /// Bind the one-shot result handler to a save-dialog request; cancel
    /// arrives as `None`.
    pub fn on_saved(
        &self,
        dialog: crate::protocol::FileDialogId,
        f: impl Fn(Option<crate::protocol::PickedFile>) -> M + 'static,
    ) {
        self.dialogs
            .borrow_mut()
            .insert(dialog.0, Box::new(move |files| f(files.into_iter().next())));
    }

    /// Content arriving at this widget because the user pasted; fires
    /// only for widgets that declared what they accept ([`Tx::accepts`]).
    pub fn on_paste(
        &self,
        w: WidgetId,
        f: impl Fn(crate::protocol::Representation) -> M + 'static,
    ) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::Pasted { clip, .. } => Some(f(clip.clone())),
                _ => None,
            }),
        );
    }

    /// Content DROPPED on this widget (docs/dnd-plan.md D1): the paste's
    /// payload with the point, the operation the core settled on, and a
    /// reorder's anchor. The transaction this message causes is the
    /// visible effect; a same-app move removes its original in it.
    pub fn on_drop(&self, w: WidgetId, f: impl Fn(Dropped) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::Dropped { point, operation, anchor, before, clip, .. } => {
                    Some(f(Dropped {
                        point: *point,
                        operation: Op::from_mask(*operation),
                        anchor: anchor.clone(),
                        before: *before,
                        clip: clip.clone(),
                    }))
                }
                _ => None,
            }),
        );
    }

    /// A drag that began on this widget ended: `Some(op)` for what the
    /// destination did, `None` for cancelled or refused. A move that
    /// landed outside this app removes its original here.
    pub fn on_drag_ended(&self, w: WidgetId, f: impl Fn(Option<Op>) -> M + 'static) {
        self.widgets.borrow_mut().entry(w.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::DragEnded { operation, .. } => Some(f(Op::from_mask(*operation))),
                _ => None,
            }),
        );
    }

    /// The template flavour of [`Self::on_drop`]: a drop on a stamped copy
    /// of `n`, the copy's keys first.
    pub fn on_drop_node(&self, n: TemplateNodeId, f: impl Fn(Path, Dropped) -> M + 'static) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceDropped { path, point, operation, anchor, before, clip, .. } => {
                    Some(f(
                        path.clone(),
                        Dropped {
                            point: *point,
                            operation: Op::from_mask(*operation),
                            anchor: anchor.clone(),
                            before: *before,
                            clip: clip.clone(),
                        },
                    ))
                }
                _ => None,
            }),
        );
    }

    /// The template flavour of [`Self::on_drag_ended`]: a stamped copy of
    /// `n` — a reorderable row is one — finished its drag; the copy's keys
    /// first. This is the registration a row's own drag_ended reaches.
    pub fn on_drag_ended_node(
        &self,
        n: TemplateNodeId,
        f: impl Fn(Path, Option<Op>) -> M + 'static,
    ) {
        self.nodes.borrow_mut().entry(n.0).or_default().push(Box::new(move |occ| match occ {
                Occurrence::InstanceDragEnded { path, operation, .. } => {
                    Some(f(path.clone(), Op::from_mask(*operation)))
                }
                _ => None,
            }),
        );
    }

    /// Bind the undone handler to one window: fires each time kaya routes an
    /// undo there, with the group's label and what the core put back.
    pub fn on_undone(
        &self,
        window: WindowId,
        f: impl Fn(String, crate::protocol::UndoDelta) -> M + 'static,
    ) {
        self.undone.borrow_mut().insert(window.0, Box::new(f));
    }

    /// The [`Messages::on_undone`] twin. A frontier typing episode
    /// redoes on the platform's own stack and reports itself as an
    /// ordinary edit, so it does not arrive here.
    pub fn on_redone(
        &self,
        window: WindowId,
        f: impl Fn(String, crate::protocol::UndoDelta) -> M + 'static,
    ) {
        self.redone.borrow_mut().insert(window.0, Box::new(f));
    }

    /// Bind the one-shot result handler to a clipboard read. The answer
    /// is at most one representation; `None` covers every way the
    /// platform declines to hand one over, and it is not an error.
    pub fn on_clipboard(
        &self,
        request: u64,
        f: impl Fn(Option<crate::protocol::Representation>) -> M + 'static,
    ) {
        self.clip_reads.borrow_mut().insert(request, Box::new(f));
    }

    /// The mapped occurrence stream: blocks for the next occurrence
    /// with a registered meaning. Unmapped occurrences fold into
    /// nothing; None is Shutdown — `while let Some(msg) = msgs.next(&ctx)`.
    pub fn next(&self, ctx: &AppCtx) -> Option<M> {
        self.next_from(ctx, || ctx.next())
    }

    fn next_from(&self, ctx: &AppCtx, mut next: impl FnMut() -> Occurrence) -> Option<M> {
        loop {
            let occ = next();
            let mapped = match &occ {
                Occurrence::Shutdown => return None,
                // THE CANVAS'S TWO ASKS ARE ANSWERED HERE AND NEVER
                // MAPPED (docs/canvas-plan.md §3.2.1): the guest
                // registered a drawing-as-a-function-of-size, so this
                // draws it, submits the one record, and keeps looping.
                // A guest opening its own transaction inside a handler
                // is the camouflage tools/check-ambient-tx.py refuses;
                // the binding has already opened this one.
                Occurrence::DrawRequested { id, size }
                | Occurrence::Tick { id, size, .. } => {
                    let time = match &occ {
                        Occurrence::Tick { time, .. } => *time,
                        _ => 0.0,
                    };
                    let box_ = Viewbox(size.0, size.1);
                    // The closure is taken OUT while it runs: it may
                    // itself declare against the same canvas, and a
                    // RefCell held across that would panic.
                    let handler = self.draws.borrow_mut().remove(&id.0);
                    if let Some((policy, f)) = handler {
                        ctx.apply(|tx| {
                            tx.ctx.viewboxes.borrow_mut().insert(id.0, box_);
                            tx.draw(*id, |d| f(d, box_, time));
                        });
                        self.draws.borrow_mut().insert(id.0, (policy, f));
                    }
                    None
                }
                // A stamped copy's canvas is never asked: the size policy
                // is a live-zone declaration in this slice, and the core
                // refuses a template-node one by name (docs/deferred.md).
                Occurrence::InstanceDrawRequested { .. } | Occurrence::InstanceTick { .. } => {
                    unreachable!("the core asks only live canvases: {occ:?}")
                }
                Occurrence::ButtonClicked { id }
                | Occurrence::Activated { id }
                | Occurrence::SelectionChanged { id }
                | Occurrence::TextChanged { id, .. }
                | Occurrence::Submitted { id, .. }
                | Occurrence::Toggled { id, .. }
                | Occurrence::ValueChanged { id, .. }
                | Occurrence::ValueCommitted { id, .. }
                | Occurrence::SortRequested { id, .. }
                | Occurrence::Pasted { id, .. }
                | Occurrence::Dropped { id, .. }
                | Occurrence::DragEnded { id, .. }
                | Occurrence::DateChanged { id, .. }
                | Occurrence::TextEdited { id, .. }
                | Occurrence::TextFormatted { id, .. }
                | Occurrence::TextSelected { id, .. }
                | Occurrence::TimeChanged { id, .. }
                | Occurrence::ColorChanged { id, .. }
                | Occurrence::RangeChanged { id, .. }
                | Occurrence::RangeCommitted { id, .. }
                | Occurrence::VideoVisibility { id, .. } => self
                    .widgets
                    .borrow()
                    .get(&id.0)
                    .and_then(|fs| fs.iter().rev().find_map(|f| f(&occ))),
                Occurrence::InstanceButtonClicked { node, .. }
                | Occurrence::InstanceActivated { node, .. }
                | Occurrence::InstanceSelectionChanged { node, .. }
                | Occurrence::InstanceTextChanged { node, .. }
                | Occurrence::InstanceSubmitted { node, .. }
                | Occurrence::InstanceToggled { node, .. }
                | Occurrence::InstanceValueChanged { node, .. }
                | Occurrence::InstanceValueCommitted { node, .. }
                | Occurrence::InstanceSortRequested { node, .. }
                | Occurrence::InstancePasted { node, .. }
                | Occurrence::InstanceDropped { node, .. }
                | Occurrence::InstanceDragEnded { node, .. }
                | Occurrence::InstanceDateChanged { node, .. }
                | Occurrence::InstanceTextEdited { node, .. }
                | Occurrence::InstanceTextFormatted { node, .. }
                | Occurrence::InstanceTextSelected { node, .. }
                | Occurrence::InstanceTimeChanged { node, .. }
                | Occurrence::InstanceColorChanged { node, .. }
                | Occurrence::InstanceRangeChanged { node, .. }
                | Occurrence::InstanceRangeCommitted { node, .. }
                | Occurrence::InstanceVideoVisibility { node, .. } => self
                    .nodes
                    .borrow()
                    .get(&node.0)
                    .and_then(|fs| fs.iter().rev().find_map(|f| f(&occ))),
                Occurrence::ImageNeeded { node, .. } | Occurrence::ImageReleased { node, .. } => {
                    if let Some(feeds) = self.image_feeds.borrow().get(&node.0) {
                        for feed in feeds {
                            feed(ctx, &occ);
                        }
                    }
                    self.nodes.borrow().get(&node.0).and_then(|fs| fs.iter().rev().find_map(|f| f(&occ)))
                }
                Occurrence::CloseRequested { window } => {
                    self.close_requested.borrow().get(&window.0).map(|f| f())
                }
                Occurrence::WindowClosed { window } => {
                    // One-shot: the window is gone; both registrations
                    // retire with it.
                    self.close_requested.borrow_mut().remove(&window.0);
                    self.window_closed.borrow_mut().remove(&window.0).map(|f| f())
                }
                Occurrence::AlertResult { alert, choice } => {
                    // One-shot: the registration retires with the result.
                    self.alerts.borrow_mut().remove(&alert.0).map(|f| f(*choice))
                }
                Occurrence::ToastResult { toast, outcome } => {
                    self.toasts.borrow_mut().remove(&toast.0).map(|f| f(*outcome))
                }
                Occurrence::NotificationResult { notification, outcome } => {
                    // The one-shot registration first (retiring), the
                    // process-level handler next, an announced drop last
                    // (docs/tasks-s9-plan.md R1).
                    let bound = self.notifications.borrow_mut().remove(&notification.0);
                    if let Some(f) = bound {
                        Some(f(outcome.clone()))
                    } else if let Some(f) = self.notification_activation.borrow().as_ref() {
                        Some(f(*notification, outcome.clone()))
                    } else {
                        notification_dropped(*notification, outcome.clone());
                        None
                    }
                }
                Occurrence::LinkOpened { route, url, params } => {
                    // NOT one-shot: a route is process-level and never
                    // retires. Route 0 is a URL no route took, and the
                    // CORE has already announced it (crates/kaya/src/
                    // links.rs) — one sentence, not one per binding.
                    let params = LinkParams { url: url.clone(), pairs: params.clone() };
                    match self.links.borrow().get(route) {
                        Some(f) => Some(f(&params)),
                        None => {
                            if *route != 0 {
                                link_unhandled(url, *route);
                            }
                            None
                        }
                    }
                }
                Occurrence::BackupLeft { backup, name, backup_file, document, measured } => {
                    let left = crate::protocol::LeftoverBackup {
                        backup: *backup,
                        name: name.clone(),
                        backup_file: crate::protocol::PickedFile {
                            handle: *backup_file,
                            name: name.clone(),
                            local_path: String::new(),
                        },
                        document: document.map(|handle| crate::protocol::PickedFile {
                            handle,
                            name: name.clone(),
                            local_path: String::new(),
                        }),
                        measured: measured.clone(),
                    };
                    match self.backup_left.borrow().as_ref() {
                        Some(f) => Some(f(left)),
                        None => {
                            backup_dropped(name);
                            None
                        }
                    }
                }
                Occurrence::FileDialogResult { dialog, files } => {
                    // One-shot, exactly as the alert: the registration
                    // retires with the result. Cancel arrives here as an
                    // EMPTY list, not a sentinel.
                    self.dialogs
                        .borrow_mut()
                        .remove(&dialog.0)
                        .map(|f| f(files.clone()))
                }
                Occurrence::ClipboardResult { request, clip } => {
                    // One-shot, exactly as the dialog: the registration
                    // retires with the answer, empty or not.
                    self.clip_reads
                        .borrow_mut()
                        .remove(request)
                        .map(|f| f(clip.clone()))
                }
                Occurrence::BackRequested { entry } => {
                    self.back_requested.borrow().get(&entry.0).map(|f| f())
                }
                Occurrence::EntryPopped { entry } => {
                    // One-shot: the entry is gone; both registrations
                    // retire with it.
                    self.back_requested.borrow_mut().remove(&entry.0);
                    self.entry_popped.borrow_mut().remove(&entry.0).map(|f| f())
                }
                Occurrence::DismissRequested { sheet } => {
                    self.dismiss_requested.borrow().get(&sheet.0).map(|f| f())
                }
                Occurrence::SheetDismissed { sheet } => {
                    // One-shot: the sheet is gone; both registrations
                    // retire with it.
                    self.dismiss_requested.borrow_mut().remove(&sheet.0);
                    self.sheet_dismissed.borrow_mut().remove(&sheet.0).map(|f| f())
                }
                Occurrence::SectionSelected { section, .. } => {
                    // NOT one-shot: sections never die and the user can
                    // return any number of times. Keyed by section —
                    // handlers scope to their creator.
                    self.section_selected.borrow().get(&section.0).map(|f| f())
                }
                Occurrence::FullscreenChanged { window, on } => {
                    self.fullscreen_changed.borrow().get(&window.0).map(|f| f(*on))
                }
                Occurrence::DocumentSelected { document, .. } => {
                    self.document_selected.borrow().get(&document.0).map(|f| f())
                }
                Occurrence::DocumentCloseRequested { document } => {
                    self.document_close_requested.borrow().get(&document.0).map(|f| f())
                }
                Occurrence::DocumentClosed { document } => {
                    self.document_selected.borrow_mut().remove(&document.0);
                    self.document_close_requested.borrow_mut().remove(&document.0);
                    self.document_moved.borrow_mut().remove(&document.0);
                    self.document_closed.borrow_mut().remove(&document.0).map(|f| f())
                }
                Occurrence::DocumentMoved { document, window, index } => {
                    self.document_moved.borrow().get(&document.0).map(|f| f(*window, *index))
                }
                Occurrence::DocumentsDetached { source, window, documents } => self
                    .documents_detached
                    .borrow()
                    .get(&source.0)
                    .map(|f| f(*window, documents.clone())),
                Occurrence::DocumentsCloseRequested { window, documents } => self
                    .documents_close_requested
                    .borrow()
                    .get(&window.0)
                    .map(|f| f(documents.clone())),
                Occurrence::NewDocumentRequested { window } => {
                    self.new_document_requested.borrow().get(&window.0).map(|f| f())
                }
                Occurrence::PlayerChanged { .. }
                | Occurrence::PlayerPosition { .. }
                | Occurrence::SeekCompleted { .. }
                | Occurrence::PlayerTracks { .. }
                | Occurrence::CaptionCue { .. }
                | Occurrence::SessionAction { .. } => self.dispatch_media(&occ),
                Occurrence::ReaderFrame { .. }
                | Occurrence::ReaderProgress { .. }
                | Occurrence::ReaderPeaks { .. }
                | Occurrence::ReaderDone { .. }
                | Occurrence::ImageLoaded { .. } => self.dispatch_reader(&occ),
                Occurrence::CaptureChanged { .. }
                | Occurrence::CapturePermission { .. }
                | Occurrence::CaptureDevices { .. }
                | Occurrence::CaptureOverrun { .. } => self.dispatch_capture(&occ),
                Occurrence::VoiceChanged { .. } => self.dispatch_voice(&occ),
                Occurrence::FontFamilies { families } => {
                    self.font_families.borrow().as_ref().map(|f| f(families))
                }
                Occurrence::FontFaces { family, faces } => {
                    self.font_faces.borrow().as_ref().map(|f| f(family, faces))
                }
                Occurrence::FontDialogResult { dialog, choice } => {
                    self.font_dialogs.borrow_mut().remove(&dialog.0).map(|f| f(choice.clone()))
                }
                // Menu occurrences key the menu-item table — their own id
                // space. Direct and node-anchored variants share it: an
                // item has exactly one anchor, so its registered mapper
                // matches the one variant that anchor can emit.
                Occurrence::MenuActivated { item }
                | Occurrence::InstanceMenuActivated { item, .. }
                | Occurrence::MenuToggled { item, .. }
                | Occurrence::InstanceMenuToggled { item, .. } => {
                    self.menu_items.borrow().get(&item.0).and_then(|f| f(&occ))
                }
                Occurrence::MenuValueChanged { group, .. }
                | Occurrence::InstanceMenuValueChanged { group, .. } => {
                    self.menu_items.borrow().get(&group.0).and_then(|f| f(&occ))
                }
                // NOT one-shot, and keyed by window. The collection mirror
                // was already reconciled in AppCtx::next, so a handler that
                // reads back sees the restored state.
                Occurrence::Undone { window, label, delta } => self
                    .undone
                    .borrow()
                    .get(&window.0)
                    .map(|f| f(label.clone(), delta.clone())),
                Occurrence::Redone { window, label, delta } => self
                    .redone
                    .borrow()
                    .get(&window.0)
                    .map(|f| f(label.clone(), delta.clone())),
            };
            if let Some(m) = mapped {
                return Some(m);
            }
        }
    }
}

/// The alert chain, in the construction-sugar tier: accumulates the
/// one atomic SHOW_ALERT record and sends it at [`AlertRef::show`]
/// (a request has a send moment, unlike a window declaration — hence
/// the terminal method, and #[must_use] so a chain that never shows
/// is a compiler warning, not a silent no-op).
#[must_use = "an alert chain sends nothing until .show()"]
pub struct AlertRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    spec: AlertSpec,
}

/// A file-picker request under construction — the alert chain's shape,
/// terminated by `show`.
#[must_use = "a file dialog shows nothing until .show()"]
pub struct FileDialogRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    spec: crate::protocol::FileDialogSpec,
}

impl FileDialogRef<'_, '_> {
    /// Present over this window instead of the primary.
    pub fn in_window(mut self, window: WindowId) -> Self {
        self.spec.window = window;
        self
    }

    /// Add an ADVISORY filter: a label and its extensions. Every
    /// platform treats these as a default view rather than a guarantee,
    /// so validate what you actually got.
    pub fn filter(mut self, label: impl Into<String>, extensions: impl Into<String>) -> Self {
        self.spec.filters.push((label.into(), extensions.into()));
        self
    }

    /// What the dialog offers: [`FileContent::Images`](crate::FileContent)
    /// opens the photo library's own picker on the phones and filters to
    /// images on the desktops (docs/photo-attach-plan.md §1).
    pub fn content(mut self, content: crate::FileContent) -> Self {
        self.spec.content = content;
        self
    }

    /// Send the request, returning its id — the handle
    /// [`Messages::on_files`] binds the one-shot result handler to.
    pub fn show(self) -> crate::protocol::FileDialogId {
        let id = self.spec.dialog;
        self.tx.ctx.replies.borrow_mut().claim_file(id.0);
        self.tx.ops.push(TxOp::ShowFileDialog(self.spec));
        id
    }
}

/// A save-dialog request under construction — the picker chain's shape,
/// terminated by `show`. The suggested name is not optional and rides the
/// constructor: a save dialog with no name in its box is one the platform
/// will not let the user complete.
#[must_use = "a save dialog shows nothing until .show()"]
pub struct SaveDialogRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    spec: crate::protocol::SaveDialogSpec,
}

impl SaveDialogRef<'_, '_> {
    /// Present over this window instead of the primary.
    pub fn in_window(mut self, window: WindowId) -> Self {
        self.spec.window = window;
        self
    }

    /// Add an ADVISORY filter: a label and its extensions, the picker's
    /// rule verbatim — a default view, never a guarantee.
    pub fn filter(mut self, label: impl Into<String>, extensions: impl Into<String>) -> Self {
        self.spec.filters.push((label.into(), extensions.into()));
        self
    }

    /// Send the request, returning its id — the handle
    /// [`Messages::on_saved`] binds the one-shot result handler to.
    pub fn show(self) -> crate::protocol::FileDialogId {
        let id = self.spec.dialog;
        self.tx.ctx.replies.borrow_mut().claim_file(id.0);
        self.tx.ops.push(TxOp::ShowSaveDialog(self.spec));
        id
    }
}

/// A font-picker request under construction, the save dialog's chain,
/// terminated by `show` (docs/font-picker-plan.md §4.2).
#[must_use = "a font dialog shows nothing until .show()"]
pub struct FontDialogRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    spec: crate::protocol::FontDialogSpec,
}

impl FontDialogRef<'_, '_> {
    /// Present over this window instead of the primary.
    pub fn in_window(mut self, window: WindowId) -> Self {
        self.spec.window = window;
        self
    }

    /// List monospaced families only.
    pub fn code_only(mut self, on: bool) -> Self {
        self.spec.code_only = on;
        self
    }

    /// Ask for a face as well as a family.
    pub fn faces(mut self, on: bool) -> Self {
        self.spec.faces = on;
        self
    }

    /// The family and face the picker opens on.
    pub fn initial(mut self, choice: &crate::protocol::FontChoice) -> Self {
        self.spec.family = choice.family.clone();
        self.spec.weight = choice.face.weight;
        self.spec.italic = choice.face.italic;
        self.spec.width = choice.face.width;
        self
    }

    /// Send the request, returning its id, the handle
    /// [`Messages::on_font_chosen`] binds the one-shot result handler to.
    pub fn show(self) -> crate::protocol::FileDialogId {
        let id = self.spec.dialog;
        self.tx.ctx.replies.borrow_mut().claim_file(id.0);
        self.tx.ops.push(TxOp::ShowFontDialog(self.spec));
        id
    }
}

/// The copy chain: a clip record under construction. Each method fills one
/// representation, and the terminal puts it on the clipboard; a second
/// `text` call replaces the field.
#[must_use = "a copy chain puts nothing on the clipboard until .send()"]
pub struct CopyRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    clip: crate::protocol::Clip,
}

impl CopyRef<'_, '_> {
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.clip.text = Some(text.into());
        self
    }

    pub fn html(mut self, html: impl Into<String>) -> Self {
        self.clip.html = Some(html.into());
        self
    }

    /// Encoded image bytes — the same currency the image property
    /// takes. What comes BACK from a paste may be a re-encode: the
    /// hosts convert freely between image types, so compare what the
    /// image IS, not the bytes it arrived in.
    pub fn image(mut self, bytes: impl Into<std::sync::Arc<[u8]>>) -> Self {
        self.clip.image = Some(crate::protocol::Blob(bytes.into()));
        self
    }

    /// Offer a picked file — the picker's own capability, put straight
    /// on the clipboard. The bytes never move through kaya.
    pub fn file(mut self, handle: crate::protocol::PickedId) -> Self {
        self.clip.files.push(handle);
        self
    }

    /// An app-defined format, round-tripped verbatim. The id reaches
    /// every platform's own registry unchanged — a UTI on Apple,
    /// RegisterClipboardFormat on Windows, a target atom on X11 and
    /// Wayland, a MIME type on Android — so it carries no spaces, and
    /// kaya does nothing clever with the bytes.
    pub fn custom(
        mut self,
        id: impl Into<String>,
        bytes: impl Into<std::sync::Arc<[u8]>>,
    ) -> Self {
        self.clip
            .custom
            .push((id.into(), crate::protocol::Blob(bytes.into())));
        self
    }

    pub fn send(self) {
        self.tx.ops.push(TxOp::Copy(self.clip));
    }
}

/// A drag operation (docs/dnd-plan.md D3): copy and move, nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Copy,
    Move,
}

impl Op {
    fn mask(self) -> u32 {
        match self {
            Op::Copy => crate::wire::DRAG_OP_COPY,
            Op::Move => crate::wire::DRAG_OP_MOVE,
        }
    }

    fn from_mask(m: u32) -> Option<Op> {
        match m {
            crate::wire::DRAG_OP_COPY => Some(Op::Copy),
            crate::wire::DRAG_OP_MOVE => Some(Op::Move),
            _ => None,
        }
    }
}

/// What a drop delivered (docs/dnd-plan.md D1): the representation, the
/// point in the destination's own coordinates, the operation the core
/// settled on, and — for a reorder — the anchor row's key path and
/// whether the drop landed before it.
#[derive(Debug, Clone)]
pub struct Dropped {
    pub point: (f64, f64),
    pub operation: Option<Op>,
    pub anchor: crate::protocol::Path,
    pub before: bool,
    pub clip: crate::protocol::Representation,
}

/// The drag chain: the copy chain's representations plus the operations
/// the source allows; `.declare()` sends it. An empty chain withdraws.
#[must_use = "a drag chain declares nothing until .declare()"]
pub struct DragRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    widget: WidgetId,
    clip: crate::protocol::Clip,
    operations: u32,
    path: crate::protocol::Path,
}

impl DragRef<'_, '_> {
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.clip.text = Some(text.into());
        self
    }

    pub fn html(mut self, html: impl Into<String>) -> Self {
        self.clip.html = Some(html.into());
        self
    }

    pub fn image(mut self, bytes: impl Into<std::sync::Arc<[u8]>>) -> Self {
        self.clip.image = Some(crate::protocol::Blob(bytes.into()));
        self
    }

    pub fn file(mut self, handle: crate::protocol::PickedId) -> Self {
        self.clip.files.push(handle);
        self
    }

    pub fn custom(
        mut self,
        id: impl Into<String>,
        bytes: impl Into<std::sync::Arc<[u8]>>,
    ) -> Self {
        self.clip
            .custom
            .push((id.into(), crate::protocol::Blob(bytes.into())));
        self
    }

    /// Allow this operation (copy, move, or both across two calls).
    pub fn allow(mut self, op: Op) -> Self {
        self.operations |= op.mask();
        self
    }

    pub fn declare(self) {
        self.tx.ops.push(TxOp::SetDragSource {
            widget: self.widget,
            clip: self.clip,
            bound: Vec::new(),
            operations: self.operations,
            path: self.path,
        });
    }
}

/// The template zone's drag chain (docs/dnd-plan.md §4): each
/// representation is a CONSTANT or the row's own FIELD — `.text(Item::
/// title())` the way `row.label(Item::title())` binds — resolved per
/// stamped copy and re-declared when that field changes. A signal has no
/// row and is refused by name; a file is a picked handle and stays
/// constant.
#[must_use = "a drag chain declares nothing until .declare()"]
pub struct TplDragRef<'t, 'b> {
    tx: &'t mut Tx<'b>,
    node: TemplateNodeId,
    clip: crate::protocol::Clip,
    text_field: Option<u32>,
    html_field: Option<u32>,
    image_field: Option<u32>,
    custom_fields: Vec<Option<u32>>,
    operations: u32,
}

impl TplDragRef<'_, '_> {
    fn field_of(src: SourceInner, what: &str) -> (Value, Option<u32>) {
        match src {
            SourceInner::Const(v) => (v, None),
            SourceInner::Field(f) => (Value::Str(String::new()), Some(f)),
            SourceInner::Signal(_) => panic!(
                "kaya: a drag payload's {what} cannot be a signal — a row template binds a \
                 constant or the row's own field (docs/dnd-plan.md §4)"
            ),
        }
    }

    pub fn text(mut self, src: impl Into<TplSource<StrKind>>) -> Self {
        let (v, f) = Self::field_of(src.into().inner, "text");
        self.clip.text = Some(match v {
            Value::Str(s) => s,
            other => panic!("kaya: drag text is {other:?}"),
        });
        self.text_field = f;
        self
    }

    pub fn html(mut self, src: impl Into<TplSource<StrKind>>) -> Self {
        let (v, f) = Self::field_of(src.into().inner, "html");
        self.clip.html = Some(match v {
            Value::Str(s) => s,
            other => panic!("kaya: drag html is {other:?}"),
        });
        self.html_field = f;
        self
    }

    pub fn image(mut self, src: impl Into<TplSource<BlobKind>>) -> Self {
        let (v, f) = Self::field_of(src.into().inner, "image");
        self.clip.image = Some(match v {
            Value::Blob(b) => b,
            Value::Str(_) => crate::protocol::Blob(std::sync::Arc::from(&[][..])),
            other => panic!("kaya: drag image is {other:?}"),
        });
        self.image_field = f;
        self
    }

    pub fn custom(mut self, id: impl Into<String>, src: impl Into<TplSource<BlobKind>>) -> Self {
        let (v, f) = Self::field_of(src.into().inner, "custom bytes");
        let bytes = match v {
            Value::Blob(b) => b,
            Value::Str(_) => crate::protocol::Blob(std::sync::Arc::from(&[][..])),
            other => panic!("kaya: drag custom bytes are {other:?}"),
        };
        self.clip.custom.push((id.into(), bytes));
        self.custom_fields.push(f);
        self
    }

    pub fn file(mut self, handle: crate::protocol::PickedId) -> Self {
        self.clip.files.push(handle);
        self
    }

    pub fn allow(mut self, op: Op) -> Self {
        self.operations |= op.mask();
        self
    }

    pub fn declare(self) {
        let mut bound = Vec::new();
        for (i, f) in self.custom_fields.iter().enumerate() {
            if let Some(field) = f {
                bound.push(crate::protocol::BoundRep {
                    slot: self.clip.slot_of_custom_bytes(i),
                    level: 0,
                    field: *field,
                });
            }
        }
        if let Some(field) = self.image_field {
            bound.push(crate::protocol::BoundRep { slot: self.clip.slot_of_image(), level: 0, field });
        }
        if let Some(field) = self.html_field {
            bound.push(crate::protocol::BoundRep { slot: self.clip.slot_of_html(), level: 0, field });
        }
        if let Some(field) = self.text_field {
            bound.push(crate::protocol::BoundRep { slot: self.clip.slot_of_text(), level: 0, field });
        }
        self.tx.ops.push(TxOp::SetDragSource {
            widget: WidgetId(self.node.0),
            clip: self.clip,
            bound,
            operations: self.operations,
            path: Vec::new(),
        });
    }
}

/// The read chain: which representations this read can use, and the
/// request id its one answer arrives under.
#[must_use = "a clipboard read asks nothing until .send()"]
pub struct ClipReadRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    request: u64,
    accepting: Vec<String>,
}

impl ClipReadRef<'_, '_> {
    pub fn text(mut self) -> Self {
        self.accepting.push("text".to_owned());
        self
    }

    pub fn html(mut self) -> Self {
        self.accepting.push("html".to_owned());
        self
    }

    pub fn image(mut self) -> Self {
        self.accepting.push("image".to_owned());
        self
    }

    pub fn files(mut self) -> Self {
        self.accepting.push("files".to_owned());
        self
    }

    /// Accept an app-defined format by id. Custom formats are tried
    /// FIRST, in the order named: an app's own format round-trips its
    /// data losslessly, which is the only reason to have one.
    pub fn custom(mut self, id: impl Into<String>) -> Self {
        self.accepting.push(id.into());
        self
    }

    /// Send the request, returning its id — the handle
    /// [`Messages::on_clipboard`] binds the one-shot handler to.
    pub fn send(self) -> u64 {
        self.tx.ops.push(TxOp::ReadClipboard {
            request: self.request,
            accepting: self.accepting.join(" "),
        });
        self.request
    }
}

impl AlertRef<'_, '_> {
    /// Present over this window instead of the primary.
    pub fn in_window(mut self, window: WindowId) -> Self {
        self.spec.window = window;
        self
    }

    pub fn title(mut self, title: &str) -> Self {
        self.spec.title = title.to_owned();
        self
    }

    pub fn message(mut self, message: &str) -> Self {
        self.spec.message = message.to_owned();
        self
    }

    /// Add an action button (at most two — the platform floor; the
    /// third is a construction-time error, matching the scene gate).
    pub fn action(mut self, label: &str) -> Self {
        assert!(
            self.spec.actions.len() < 2,
            "kaya: an alert carries at most 2 actions (the platform floor)"
        );
        self.spec.actions.push(label.to_owned());
        self
    }

    /// Name the always-present cancel slot. Required — no binding
    /// invents a default label (no hidden English in the floor).
    pub fn cancel(mut self, label: &str) -> Self {
        self.spec.cancel = label.to_owned();
        self
    }

    /// Send the request, returning its id — the handle
    /// [`Messages::on_alert`] binds the one-shot result handler to.
    pub fn show(self) -> AlertId {
        assert!(
            !self.spec.cancel.is_empty(),
            "kaya: the cancel slot always exists and needs a name — \
             call .cancel(label) before .show()"
        );
        let id = self.spec.alert;
        self.tx.ctx.replies.borrow_mut().claim_alert(id.0);
        self.tx.ops.push(TxOp::ShowAlert(self.spec));
        id
    }
}

/// A toast under construction (docs/toast-plan.md T3-T6).
#[must_use = "a toast shows nothing until .show()"]
pub struct ToastRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    spec: crate::protocol::ToastSpec,
}

impl ToastRef<'_, '_> {
    /// Offer one button, labelled by the app; its press answers `Action`.
    pub fn action(mut self, label: &str) -> Self {
        if self.spec.action == crate::protocol::ToastAction::None {
            self.spec.action = crate::protocol::ToastAction::App;
        }
        self.spec.action_label = label.to_owned();
        self
    }

    /// Make the button the window's undo of THIS transaction's step: the
    /// transaction must be `undoable`, and the press undoes it exactly as
    /// Edit > Undo would (`on_undone` hears it), then answers `Action`.
    pub fn undo(mut self) -> Self {
        self.spec.action = crate::protocol::ToastAction::Undo;
        self
    }

    /// The platform's longer duration instead of its shorter one.
    pub fn long(mut self) -> Self {
        self.spec.duration = crate::protocol::ToastDuration::Long;
        self
    }

    /// Show it in this window instead of the primary.
    pub fn in_window(mut self, window: WindowId) -> Self {
        self.spec.window = window;
        self
    }

    pub fn show(self) -> crate::protocol::ToastId {
        assert!(
            self.spec.action != crate::protocol::ToastAction::Undo
                || !self.spec.action_label.is_empty(),
            "kaya: an undo toast's button needs a label — call .action(label) before .show()"
        );
        let id = self.spec.toast;
        self.tx.ops.push(TxOp::ShowToast(self.spec));
        id
    }
}

/// A local notification under construction (docs/tasks-s3-plan.md N1):
/// the alert's chain without a window, and `at` for the OS scheduler.
#[must_use = "a notification posts nothing until .show()"]
pub struct NotificationRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    spec: crate::protocol::NotificationSpec,
}

impl NotificationRef<'_, '_> {
    pub fn title(mut self, title: &str) -> Self {
        self.spec.title = title.to_owned();
        self
    }

    pub fn body(mut self, body: &str) -> Self {
        self.spec.body = body.to_owned();
        self
    }

    /// A text field on the notification with this placeholder, where the
    /// process can show one (`Capabilities::notification_reply`): what the
    /// user sends answers [`NotificationOutcome::Replied`] with the text.
    /// Elsewhere the notification posts without it, and a click answers
    /// `Activated` (docs/notification-reply-plan.md).
    ///
    /// [`NotificationOutcome::Replied`]: crate::protocol::NotificationOutcome::Replied
    pub fn reply(mut self, placeholder: &str) -> Self {
        self.spec.reply = placeholder.to_owned();
        self
    }

    /// When the platform fires it: a UNIX time in seconds, handed to the OS
    /// scheduler where one exists. Unset (0) posts now.
    pub fn at(mut self, unix_seconds: u64) -> Self {
        self.spec.at = unix_seconds;
        self
    }

    /// Send the request, returning its id — the handle
    /// [`Messages::on_notification`] binds the one-shot result handler to.
    pub fn show(self) -> crate::protocol::NotificationId {
        assert!(
            !self.spec.title.is_empty(),
            "kaya: a notification needs a title — call .title(text) before .show()"
        );
        let id = self.spec.notification;
        self.tx.ops.push(TxOp::ShowNotification(self.spec));
        id
    }
}

/// The window-prop chain, in the construction-sugar tier: mirrors
/// the Widget proxy (`Binding conventions`: Rust chains).
pub struct WindowRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    window: WindowId,
    dock_player: Option<crate::protocol::PlayerId>,
}

impl<'t, 'a> WindowRef<'t, 'a> {
    /// Append a top-level menu to this window's command catalog (DESIGN.md,
    /// Menus). The body declares the children through the [`MenuItems`]
    /// proxy; the chain ends with [`MenuRef::id`], or
    /// [`MenuRef::into_parts`] to keep the body's handles. Append-only and
    /// live, and the bar accepts only grouping nodes.
    pub fn menu<R>(
        self,
        label: impl Into<MenuSource<StrKind>>,
        body: impl FnOnce(&mut MenuItems<'_, 'a, BarAnchor>) -> R,
    ) -> MenuRef<'t, 'a, R> {
        let WindowRef { tx, window, .. } = self;
        let item = tx.menu_item(MenuItemKind::Menu);
        label.into().apply(tx, item, MenuProp::Label);
        tx.ops.push(TxOp::MenubarAppend { window, item });
        let out = {
            let mut children = MenuItems {
                tx: &mut *tx,
                slot: ItemSlot::Parent(item),
                roots: Vec::new(),
                _anchor: PhantomData,
            };
            body(&mut children)
        };
        MenuRef { out, item, tx }
    }

    /// Append a top-level radio group to this window's command catalog — a
    /// `radio_group` is admissible wherever a `menu` grouping node is,
    /// including at bar level. The body declares only options (the closed
    /// grammar, held by the [`RadioOptions`] type); chain
    /// [`RadioGroupRef::value`] AFTER the body so the selected index has
    /// options to address.
    pub fn radio_group<R>(
        self,
        label: impl Into<MenuSource<StrKind>>,
        body: impl FnOnce(&mut RadioOptions<'_, 'a, BarAnchor>) -> R,
    ) -> RadioGroupRef<'t, 'a, R> {
        let WindowRef { tx, window, .. } = self;
        let item = tx.menu_item(MenuItemKind::RadioGroup);
        label.into().apply(tx, item, MenuProp::Label);
        tx.ops.push(TxOp::MenubarAppend { window, item });
        let out = {
            let mut options = RadioOptions {
                tx: &mut *tx,
                group: item,
                _anchor: PhantomData,
            };
            body(&mut options)
        };
        RadioGroupRef { out, item, tx }
    }
}

impl WindowRef<'_, '_> {
    /// Take back the session scope this window was saved under (SR9); an id
    /// that moved loses it, with one line naming both.
    pub fn restore(self, saved: WindowId) -> Self {
        let now = crate::session::Scope::Window(self.window.0);
        if let Err(why) = crate::session::adopt(crate::session::Scope::Window(saved.0), now) {
            eprintln!("{why}");
        }
        self
    }

    /// The surface's title (title bar / switcher label / task label).
    pub fn title(self, title: &str) -> Self {
        self.tx
            .set_window_prop(self.window, WindowProp::Title, title);
        self
    }

    /// The ADVISORY content-size request in DIP.
    pub fn size(self, width: f64, height: f64) -> Self {
        self.tx
            .set_window_prop(self.window, WindowProp::Width, width);
        self.tx
            .set_window_prop(self.window, WindowProp::Height, height);
        self
    }

    /// Who owns the chrome close: true arms the veto class (the
    /// close button emits close_requested and nothing closes until
    /// destroy_window agrees).
    pub fn veto_close(self, on: bool) -> Self {
        self.tx
            .set_window_prop(self.window, WindowProp::VetoClose, on);
        self
    }

    /// The ceiling on how many of this window's stack entries present side
    /// by side (docs/multicolumn-plan.md); the root refuses 0 and anything
    /// above 3.
    pub fn panes(self, ceiling: u32) -> Self {
        self.tx
            .set_window_prop(self.window, WindowProp::Panes, i64::from(ceiling));
        self
    }

    /// Say this surface holds unsaved work: the backend shows its platform's
    /// own affordance, and nothing on the phones (docs/dirty-plan.md D2/D4).
    pub fn dirty(self, on: bool) -> Self {
        self.tx.set_window_prop(self.window, WindowProp::Dirty, on);
        self
    }

    /// The window CONTENT INSET, in layout units — LAYOUT, not appearance
    /// (docs/styling-plan.md D3). 16 unless you say otherwise; 0 is full
    /// bleed, honored unconditionally. A platform's safe area is a separate
    /// fact and is not removed by it.
    pub fn inset(self, units: f64) -> Self {
        self.tx.set_window_prop(self.window, WindowProp::Inset, units);
        self
    }

    /// How this window presents its sections — ADVISORY, the
    /// width/height precedent: honored where the platform has the
    /// idiom, nearest thing otherwise, ignored on the phones.
    pub fn sections_presentation(self, hint: crate::SectionsPresentation) -> Self {
        let raw = match hint {
            crate::SectionsPresentation::Auto => 0i64,
            crate::SectionsPresentation::Bar => 1,
            crate::SectionsPresentation::Sidebar => 2,
        };
        self.tx
            .set_window_prop(self.window, WindowProp::SectionsPresentation, raw);
        self
    }

    /// The app's own appearance, applied process-wide from the default
    /// window (docs/tasks-s2b-plan.md R1-R3). Written again from a handler
    /// through [`Tx::set_window_prop`] with [`WindowProp::Appearance`].
    pub fn appearance(self, mode: crate::Appearance) -> Self {
        self.tx
            .set_window_prop(self.window, WindowProp::Appearance, crate::appearance_raw(mode));
        self
    }

    /// WINDOW MEMORY, ON BY DEFAULT (docs/tasks-s4-plan.md P4): the window
    /// opens at the frame the previous process left it at, saved under
    /// kaya's own reserved preference key. `remember_frame(false)` opts a
    /// window out; the phones have no window frame and the prop is inert
    /// there.
    pub fn remember_frame(self, on: bool) -> Self {
        self.tx
            .set_window_prop(self.window, WindowProp::RememberFrame, on);
        self
    }

    /// Whether the window fills its screen (docs/fullscreen-plan.md). The
    /// user can change it through the platform's own door, which reaches
    /// [`Messages::on_fullscreen_changed`]; a toggle writes `!on` from the
    /// state the app already holds.
    pub fn fullscreen(self, on: bool) -> Self {
        self.tx.set_window_prop(self.window, WindowProp::Fullscreen, on);
        self
    }

    /// Draw the platform's "+" on a window with documents; pressing it
    /// fires [`Messages::on_new_document`] (docs/doctabs-plan.md §2.1).
    pub fn new_document(self, on: bool) -> Self {
        self.tx.set_window_prop(self.window, WindowProp::NewDocument, on);
        self
    }

    /// The player the [`WindowRef::dock`] declared after it shows
    /// (docs/media-player-plan.md M17).
    pub fn dock_player(mut self, player: crate::protocol::PlayerId) -> Self {
        self.dock_player = Some(player);
        self
    }

    /// This window's DOCK, the surface under every pane and above a phone's
    /// tab bar (docs/styling-pass-plan.md Y8): `dock` is a fresh surface id,
    /// and `build` makes the root it shows, returning `(root, value)`; the
    /// value comes back out. One per window.
    pub fn dock<R>(self, dock: WindowId, build: impl FnOnce(&mut Tx<'_>) -> (WidgetId, R)) -> R {
        self.tx.ops.push(TxOp::AttachDock { window: self.window, dock });
        if let Some(player) = self.dock_player {
            self.tx.ops.push(TxOp::SetDockPlayer { dock, player: Some(player) });
        }
        let (root, value) = build(self.tx);
        self.tx.mount_in(dock, root);
        value
    }

    pub fn id(&self) -> WindowId {
        self.window
    }
}

/// The prop proxy a push_entry chain rides:
/// `tx.push_entry(WindowId(7)).title("detail").intercept_back(true)`.
pub struct EntryRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    entry: WindowId,
}

impl EntryRef<'_, '_> {
    /// The entry's title — the back affordance's label source (the
    /// iOS back button, the desktop headers).
    pub fn title(self, title: &str) -> Self {
        self.tx.set_entry_prop(self.entry, EntryProp::Title, title);
        self
    }

    /// The close-veto class transplanted to POP: armed, the back
    /// affordance emits back_requested and nothing pops until the
    /// app answers with pop_entry.
    pub fn intercept_back(self, on: bool) -> Self {
        self.tx
            .set_entry_prop(self.entry, EntryProp::InterceptBack, on);
        self
    }

    pub fn id(&self) -> WindowId {
        self.entry
    }
}

pub struct SheetRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    sheet: WindowId,
}

impl SheetRef<'_, '_> {
    /// The sheet's accessible name everywhere, and its drawn header where
    /// the platform draws one (GNOME's and Windows' dialogs).
    pub fn title(self, title: &str) -> Self {
        self.tx.set_sheet_prop(self.sheet, SheetProp::Title, title);
        self
    }

    /// The dismiss-veto class: armed, the cancel path emits
    /// dismiss_requested and nothing goes until the app answers with
    /// dismiss_sheet.
    pub fn intercept_dismiss(self, on: bool) -> Self {
        self.tx.set_sheet_prop(self.sheet, SheetProp::InterceptDismiss, on);
        self
    }

    /// The height the phones open the sheet at; the desktops have nothing
    /// to say and ignore it (docs/sheet-plan.md §1.4).
    pub fn detent(self, detent: Detent) -> Self {
        let raw = match detent {
            Detent::Medium => crate::wire::DETENT_MEDIUM,
            Detent::Large => crate::wire::DETENT_LARGE,
        };
        self.tx.set_sheet_prop(self.sheet, SheetProp::Detent, i64::from(raw));
        self
    }

    pub fn id(&self) -> WindowId {
        self.sheet
    }
}

pub struct DocumentRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    document: WindowId,
}

impl DocumentRef<'_, '_> {
    /// Take back the session scope this document was saved under (SR9).
    pub fn restore(self, saved: WindowId) -> Self {
        let now = crate::session::Scope::Document(self.document.0);
        if let Err(why) = crate::session::adopt(crate::session::Scope::Document(saved.0), now) {
            eprintln!("{why}");
        }
        self
    }

    /// The tab's label, the phone list's row, and the chrome title while
    /// this document is active.
    pub fn title(self, title: impl Into<LiveSource<StrKind>>) -> Self {
        match title.into().inner {
            LiveInner::Const(v) => self.tx.set_document_prop(self.document, DocumentProp::Title, v),
            LiveInner::Signal(s) => self.tx.bind_document_prop(self.document, DocumentProp::Title, s),
        }
        self
    }

    /// The tab's tooltip; a full path, typically. Phones show none.
    pub fn tooltip(self, text: &str) -> Self {
        self.tx.set_document_prop(self.document, DocumentProp::Tooltip, text);
        self
    }

    /// Unsaved work: the platform's mark on the tab, and on the window while
    /// active. Arms nothing.
    pub fn dirty(self, on: impl Into<LiveSource<BoolKind>>) -> Self {
        match on.into().inner {
            LiveInner::Const(v) => self.tx.set_document_prop(self.document, DocumentProp::Dirty, v),
            LiveInner::Signal(s) => self.tx.bind_document_prop(self.document, DocumentProp::Dirty, s),
        }
        self
    }

    /// The close-veto class: armed, the user's close emits
    /// document_close_requested and nothing closes until close_document.
    pub fn intercept_close(self, on: bool) -> Self {
        self.tx.set_document_prop(self.document, DocumentProp::InterceptClose, on);
        self
    }

    /// Make this document the active one, in the same transaction.
    pub fn select(self) -> Self {
        self.tx.select_document(self.document);
        self
    }

    pub fn id(&self) -> WindowId {
        self.document
    }
}

pub struct SectionRef<'t, 'a> {
    tx: &'t mut Tx<'a>,
    section: WindowId,
}

impl SectionRef<'_, '_> {
    /// The switcher item's label — the tab title on every platform.
    pub fn title(self, title: &str) -> Self {
        self.tx
            .set_section_prop(self.section, SectionProp::Title, title);
        self
    }

    /// The switcher item's icon (the blob channel, the image-source
    /// shape): rendered where the platform's switcher shows icons.
    pub fn icon(self, bytes: &[u8]) -> Self {
        self.tx
            .set_section_prop(self.section, SectionProp::Icon, Value::Blob(bytes.into()));
        self
    }

    /// The switcher item's SEMANTIC ICON ([`Symbol`]): a concept each
    /// backend draws in its own platform's symbol set — a tab bar
    /// without icons is not the platform's real thing, and a blob is
    /// the wrong primitive for a STANDARD one. Beside `icon`, not
    /// instead of it: app-specific art still rides the blob.
    pub fn symbol(self, symbol: crate::Symbol) -> Self {
        self.tx
            .set_section_prop(self.section, SectionProp::Symbol, symbol as i64);
        self
    }

    /// The switcher item's count, a number or a signal; zero clears
    /// (docs/tasks-s2-plan.md T2).
    pub fn badge(self, count: impl Into<LiveSource<F64Kind>>) -> Self {
        match count.into().inner {
            LiveInner::Const(value) => {
                self.tx.set_section_prop(self.section, SectionProp::Badge, value)
            }
            LiveInner::Signal(signal) => {
                self.tx.bind_section_prop(self.section, SectionProp::Badge, signal)
            }
        }
        self
    }

    pub fn id(&self) -> WindowId {
        self.section
    }
}

// --- Menus: the command vocabulary's construction sugar ------------------
//
// One item vocabulary, two anchors (DESIGN.md, Menus): the anchor decides
// the SPELLING, never the item kinds. Chains are ephemeral borrow-checked
// proxies: they reborrow the transaction, die with their statement, and
// end with `.id()` where the durable handle must outlive them. Handlers
// scope to their creator — no app-global menu dispatcher exists.

/// The one shortcut-spelling parser in the Rust binding (layer 1: the
/// parser lives in ONE place per binding, never at call sites). Accepts
/// ASCII case variants and any modifier ordering, and canonicalizes to the
/// wire spelling — lowercase, in `primary`, `shift`, `alt`, key order.
/// Rejects whitespace, repeated modifiers, the platform aliases, and
/// multiple or missing keys. POLICY stays at the root: the binding spells,
/// the root judges.
fn normalize_shortcut(spelling: &str) -> String {
    assert!(!spelling.is_empty(), "kaya: shortcut spelling is empty");
    assert!(
        !spelling.chars().any(|c| c.is_whitespace()),
        "kaya: shortcut {spelling:?} contains whitespace"
    );
    let lower = spelling.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('+').collect();
    assert!(
        parts.iter().all(|p| !p.is_empty()),
        "kaya: shortcut {spelling:?} has an empty token"
    );
    let (mods, key) = parts.split_at(parts.len() - 1);
    let key = key[0];
    let (mut primary, mut shift, mut alt) = (false, false, false);
    for m in mods {
        let slot = match *m {
            "primary" => &mut primary,
            "shift" => &mut shift,
            "alt" => &mut alt,
            "ctrl" | "control" | "cmd" | "command" | "option" | "opt" | "meta" | "super"
            | "win" => panic!(
                "kaya: shortcut {spelling:?}: {m:?} is a platform alias — spell the \
                 platform-decided modifier \"primary\" (cmd on Apple hosts, ctrl elsewhere)"
            ),
            other => panic!(
                "kaya: shortcut {spelling:?} has an unknown modifier {other:?} \
                 (the portable modifiers are primary, shift, alt)"
            ),
        };
        assert!(!*slot, "kaya: shortcut {spelling:?} repeats modifier {m:?}");
        *slot = true;
    }
    assert!(
        !matches!(key, "primary" | "shift" | "alt"),
        "kaya: shortcut {spelling:?} has no key (modifiers only)"
    );
    let mut canonical = String::new();
    if primary {
        canonical.push_str("primary+");
    }
    if shift {
        canonical.push_str("shift+");
    }
    if alt {
        canonical.push_str("alt+");
    }
    canonical.push_str(key);
    canonical
}

/// One of the two addressable sources a menu property binds to: a constant
/// or a signal, enforced at compile time by a missing `Field` conversion:
///
/// ```compile_fail
/// fn zone_rule(title: kaya::Field<<String as kaya::KayaField>::Kind>) {
///     let _: kaya::MenuSource<_> = title.into(); // no element sources on menu props
/// }
/// ```
///
/// Everywhere a bindable menu prop appears, both spellings work:
/// `m.item("Save")` and `m.item(title_signal)`.
pub struct MenuSource<K> {
    inner: MenuSourceInner,
    _kind: PhantomData<K>,
}

enum MenuSourceInner {
    Const(Value),
    Signal(SignalId),
}

impl From<&str> for MenuSource<StrKind> {
    fn from(s: &str) -> Self {
        MenuSource {
            inner: MenuSourceInner::Const(Value::Str(s.to_owned())),
            _kind: PhantomData,
        }
    }
}

impl From<bool> for MenuSource<BoolKind> {
    fn from(b: bool) -> Self {
        MenuSource {
            inner: MenuSourceInner::Const(Value::Bool(b)),
            _kind: PhantomData,
        }
    }
}

impl From<f64> for MenuSource<F64Kind> {
    fn from(x: f64) -> Self {
        MenuSource {
            inner: MenuSourceInner::Const(Value::F64(x)),
            _kind: PhantomData,
        }
    }
}

/// A radio group's `value` is a 0-based option index; the integer
/// spelling (`.value(1)`) is the natural one.
impl From<usize> for MenuSource<F64Kind> {
    fn from(n: usize) -> Self {
        MenuSource {
            inner: MenuSourceInner::Const(Value::F64(n as f64)),
            _kind: PhantomData,
        }
    }
}

impl<K> From<SignalId> for MenuSource<K> {
    fn from(s: SignalId) -> Self {
        MenuSource {
            inner: MenuSourceInner::Signal(s),
            _kind: PhantomData,
        }
    }
}

impl<K> MenuSource<K> {
    fn apply(self, tx: &mut Tx<'_>, item: MenuItemId, prop: MenuProp) {
        let value = match self.inner {
            MenuSourceInner::Const(v) => PropValue::Const(v),
            MenuSourceInner::Signal(s) => PropValue::Signal(s),
        };
        tx.ops.push(TxOp::SetMenuProp { item, prop, value });
    }
}

mod menu_sealed {
    pub trait Sealed {}
}

/// The anchor a catalog under construction belongs to — a marker threaded
/// through [`MenuItems`] so the type system carries the one anchor-dependent
/// rule (shortcuts). Sealed: the three anchors below are the vocabulary.
pub trait MenuAnchor: menu_sealed::Sealed {}

/// The anchors where a shortcut may be spelled — refused at compile time
/// where the anchor is known to lack one ([`ContextAnchor`]):
///
/// ```compile_fail
/// fn zone_rule(m: &mut kaya::MenuItems<'_, '_, kaya::ContextAnchor>) {
///     m.item("Rename").shortcut("primary+r"); // no catalog home on a context anchor
/// }
/// ```
///
/// The rule covers every leaf kind:
///
/// ```compile_fail
/// fn toggle_rule(m: &mut kaya::MenuItems<'_, '_, kaya::ContextAnchor>) {
///     m.toggle("Details").shortcut("primary+backslash"); // no catalog home
/// }
/// ```
///
/// ```compile_fail
/// fn option_rule(m: &mut kaya::MenuItems<'_, '_, kaya::ContextAnchor>) {
///     m.radio_group("Sort", |o| {
///         o.option("Name").shortcut("primary+1"); // no catalog home
///     });
/// }
/// ```
///
/// The same code minus the gated call must still compile:
///
/// ```
/// fn legal_context_forms(m: &mut kaya::MenuItems<'_, '_, kaya::ContextAnchor>) {
///     m.item("Rename");
///     m.toggle("Details");
///     m.radio_group("Sort", |o| {
///         o.option("Name");
///     });
/// }
/// fn legal_catalog_forms(m: &mut kaya::MenuItems<'_, '_, kaya::BarAnchor>) {
///     m.item("Save").shortcut("primary+s");
///     m.item("Settings…").role(kaya::MenuRole::Settings);
///     m.toggle("Details").shortcut("primary+backslash");
///     m.radio_group("Sort", |o| {
///         o.option("Name").shortcut("primary+1");
///     });
/// }
/// ```
///
/// A role names a standard command in the window catalog, so it is refused
/// on a context anchor too:
///
/// ```compile_fail
/// fn role_rule(m: &mut kaya::MenuItems<'_, '_, kaya::ContextAnchor>) {
///     m.item("Settings…").role(kaya::MenuRole::Settings); // no catalog home
/// }
/// ```
///
/// [`AnyAnchor`] (reopened chains) keeps the method and defers the same
/// judgment to the root, which knows the retained item's real anchor.
pub trait CatalogHome: MenuAnchor {}

/// The window catalog (the bar): a catalog home — shortcuts and
/// roles live here.
pub struct BarAnchor;
/// A widget/node context menu: no shortcuts and no roles, held by
/// the type.
pub struct ContextAnchor;
/// A reopened chain over a retained item ([`Tx::menu`]): the anchor is
/// known to the root, not the type — shortcut stays spellable and the
/// root judges.
pub struct AnyAnchor;

impl menu_sealed::Sealed for BarAnchor {}
impl MenuAnchor for BarAnchor {}
impl CatalogHome for BarAnchor {}
impl menu_sealed::Sealed for ContextAnchor {}
impl MenuAnchor for ContextAnchor {}
impl menu_sealed::Sealed for AnyAnchor {}
impl MenuAnchor for AnyAnchor {}
impl CatalogHome for AnyAnchor {}

/// Which edge of its row a context item's swipe comes from, and whether a
/// full swipe runs it (docs/swipe-actions-plan.md §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swipe {
    Leading = 1,
    Trailing = 2,
    LeadingFull = 3,
    TrailingFull = 4,
}

impl ActionRef<'_, '_, ContextAnchor> {
    /// Make this context action a swipe on its row: at most one item per edge
    /// takes the full swipe. Where a platform has no row swipe the action
    /// stays in the context menu, which it always is
    /// (docs/swipe-actions-plan.md R1-R3). Context actions only, held by the
    /// type. Const-only.
    pub fn swipe(self, swipe: Swipe) -> Self {
        self.tx.set_menu_prop(self.item, MenuProp::Swipe, swipe as i64);
        self
    }
}

/// Where a builder seats the items it creates: under a grouping parent,
/// attached to a live widget's context anchor, or collected free for a
/// later template-node attach.
enum ItemSlot {
    Parent(MenuItemId),
    Widget(WidgetId),
    Free,
}

/// The menu-children builder: the body-closure proxy every grouping slot
/// hands out. A radio option is not in its grammar, so a loose option is
/// a compile error:
///
/// ```compile_fail
/// fn zone_rule(m: &mut kaya::MenuItems<'_, '_, kaya::BarAnchor>) {
///     m.option("Loose"); // options exist only inside a radio_group body
/// }
/// ```
///
/// Every creator emits the item, its label and its seating record eagerly,
/// then returns the kind's chain proxy.
pub struct MenuItems<'t, 'b, A: MenuAnchor> {
    tx: &'t mut Tx<'b>,
    slot: ItemSlot,
    roots: Vec<MenuItemId>,
    _anchor: PhantomData<A>,
}

impl<'t, 'b, A: MenuAnchor> MenuItems<'t, 'b, A> {
    fn create(&mut self, kind: MenuItemKind, label: Option<MenuSource<StrKind>>) -> MenuItemId {
        let item = self.tx.menu_item(kind);
        if let Some(label) = label {
            label.apply(self.tx, item, MenuProp::Label);
        }
        match self.slot {
            ItemSlot::Parent(parent) => {
                self.tx.ops.push(TxOp::MenuItemAppend { parent, child: item })
            }
            ItemSlot::Widget(widget) => {
                self.tx.ops.push(TxOp::ContextAttach { widget, item })
            }
            ItemSlot::Free => self.roots.push(item),
        }
        item
    }

    /// An action — a leaf command firing exactly one `menu_activated`
    /// occurrence (click OR shortcut: one occurrence, one dispatch
    /// path). End with `.id()` and bind [`Messages::on_menu_item`] to
    /// the handle.
    pub fn item(&mut self, label: impl Into<MenuSource<StrKind>>) -> ActionRef<'_, 'b, A> {
        let item = self.create(MenuItemKind::Action, Some(label.into()));
        ActionRef {
            tx: &mut *self.tx,
            item,
            _anchor: PhantomData,
        }
    }

    /// A toggle — a stateful leaf reusing the Checkbox contract: user
    /// flips emit `menu_toggled`; programmatic `checked` writes are
    /// quiet. Bind [`Messages::on_menu_toggle`] to the handle.
    pub fn toggle(&mut self, label: impl Into<MenuSource<StrKind>>) -> ToggleRef<'_, 'b, A> {
        let item = self.create(MenuItemKind::Toggle, Some(label.into()));
        ToggleRef {
            tx: &mut *self.tx,
            item,
            _anchor: PhantomData,
        }
    }

    /// A nested menu — grouping, never navigation. One nested grouping
    /// level is the cap (root-checked): bar > menu > menu > leaf is the
    /// deepest legal bar shape.
    pub fn menu<R>(
        &mut self,
        label: impl Into<MenuSource<StrKind>>,
        body: impl FnOnce(&mut MenuItems<'_, 'b, A>) -> R,
    ) -> MenuRef<'_, 'b, R> {
        let item = self.create(MenuItemKind::Menu, Some(label.into()));
        let out = {
            let mut children = MenuItems {
                tx: &mut *self.tx,
                slot: ItemSlot::Parent(item),
                roots: Vec::new(),
                _anchor: PhantomData,
            };
            body(&mut children)
        };
        MenuRef {
            out,
            item,
            tx: &mut *self.tx,
        }
    }

    /// A nested radio group — the Choice contract inline, with the
    /// platform's checkmark idiom. The body declares only options;
    /// chain [`RadioGroupRef::value`] after it. Bind
    /// [`Messages::on_menu_select`] to the group handle.
    pub fn radio_group<R>(
        &mut self,
        label: impl Into<MenuSource<StrKind>>,
        body: impl FnOnce(&mut RadioOptions<'_, 'b, A>) -> R,
    ) -> RadioGroupRef<'_, 'b, R> {
        let item = self.create(MenuItemKind::RadioGroup, Some(label.into()));
        let out = {
            let mut options = RadioOptions {
                tx: &mut *self.tx,
                group: item,
                _anchor: PhantomData,
            };
            body(&mut options)
        };
        RadioGroupRef {
            out,
            item,
            tx: &mut *self.tx,
        }
    }

    /// Native grouping chrome: no label, no props, no handle.
    pub fn separator(&mut self) {
        let _ = self.create(MenuItemKind::Separator, None);
    }
}

/// The radio-group-children builder: a `radio_group` accepts ONLY
/// `radio_option` children, so this proxy has exactly one creator — any
/// other item kind inside a radio group is a compile error:
///
/// ```compile_fail
/// fn zone_rule(o: &mut kaya::RadioOptions<'_, '_>) {
///     o.item("Save"); // a radio group admits only options
/// }
/// ```
pub struct RadioOptions<'t, 'b, A: MenuAnchor> {
    tx: &'t mut Tx<'b>,
    group: MenuItemId,
    _anchor: PhantomData<A>,
}

impl<'t, 'b, A: MenuAnchor> RadioOptions<'t, 'b, A> {
    /// One labeled option, appended in declaration order — the order
    /// IS the index vocabulary the group's `value` selects over.
    pub fn option(&mut self, label: impl Into<MenuSource<StrKind>>) -> OptionRef<'_, 'b, A> {
        let item = self.tx.menu_item(MenuItemKind::RadioOption);
        label.into().apply(self.tx, item, MenuProp::Label);
        self.tx.ops.push(TxOp::MenuItemAppend {
            parent: self.group,
            child: item,
        });
        OptionRef {
            tx: &mut *self.tx,
            item,
            _anchor: PhantomData,
        }
    }
}

/// The role vocabulary (spec enum "role"): semantic emphasis, closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// An action whose press destroys something — the platform's own
    /// destructive affordance (red text on Apple, error-role container
    /// on Material, `.destructive-action` on GTK).
    Destructive = 1,
    /// THE primary action — one per dialog's worth of emphasis: the
    /// default-button treatment on every platform.
    Prominent = 2,
    /// A text hierarchy heading — the platform's heading text style AND
    /// the accessibility heading trait assistive users skim by.
    Heading = 3,
    /// A heading's counterpart under the content it explains: the
    /// platform's caption/footnote text tier. The AX fact rides only where
    /// the platform has one (GTK's Caption role), the same carve-out
    /// destructive and prominent live under.
    Caption = 4,
    /// An action at LOW emphasis — a row's accessory (Details, Open) that
    /// must not out-shout the content beside it: a text button on Material,
    /// borderless on Apple, `.flat` on GTK, the subtle style on WinUI.
    Plain = 5,
    /// A checkbox drawn as the platform's switch (docs/tasks-s2-plan.md T1).
    Switch = 6,
    /// A label drawn as the platform's link to its `href` (docs/tasks-s2-plan.md T3).
    Link = 7,
    /// A row drawn as ONE text field with its buttons, in the platform's own
    /// style; a prominent symbol-only button in or beside it is its send,
    /// undrawn on macOS where Return sends (docs/composer-plan.md §4, §5).
    Composer = 8,
    /// A checkbox drawn as the platform's toggle button, its glyph the
    /// [`Symbol`] it declares, filled while checked where the platform has a
    /// filled form (docs/media-player-plan.md M8).
    Toggle = 9,
}

/// Which platform a per-platform brand value is for (spec enum "platform";
/// docs/styling-plan.md Slice 2b). There is no `Platform::current()` — a
/// binding cannot answer that (the JVM says "Linux" on Android).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Mac = 1,
    Ios = 2,
    Linux = 3,
    Windows = 4,
    Android = 5,
}

/// The semantic icon vocabulary (spec enum "symbol"; docs/styling-plan.md
/// D6): an app names a concept and each backend draws its own platform's
/// glyph. The discriminants are wire values and append-only — a new
/// concept takes 37.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Symbol {
    Add = 1,
    Remove = 2,
    /// Destroying something, the wastebasket idiom — distinct from
    /// `Remove`, which takes an item out of a list.
    Delete = 3,
    Edit = 4,
    /// Confirmation, the checkmark idiom.
    Done = 5,
    /// Dismissal, the ✕ idiom — not `Delete`.
    Close = 6,
    Search = 7,
    Settings = 8,
    Refresh = 9,
    Info = 10,
    Warning = 11,
    /// The direction-relative pair: every platform mirrors these under
    /// a right-to-left layout, so they mean BACKWARD and FORWARD in
    /// reading order, never "left" and "right".
    Back = 12,
    Forward = 13,
    /// The overflow affordance (the ellipsis idiom).
    More = 14,
    Copy = 15,
    Paste = 16,
    /// Favourite.
    Star = 17,
    Lock = 18,
    /// A person or account.
    Person = 19,
    Home = 20,
    /// The emoji picker (docs/composer-plan.md §2).
    Emoji = 21,
    /// Send: an up arrow on Apple, a paper plane elsewhere.
    Send = 22,
    /// Attach something.
    Attach = 23,
    /// Record audio.
    Mic = 24,
    /// A picture that is not there: a failed image (docs/network-images-plan.md N4).
    ImageMissing = 25,
    /// Start playback (docs/media-player-plan.md M8).
    Play = 26,
    Pause = 27,
    Next = 28,
    Previous = 29,
    Shuffle = 30,
    Repeat = 31,
    RepeatOne = 32,
    Volume = 33,
    Queue = 34,
    /// A liked item, the heart idiom; `Star` stays the generic favourite.
    Favorite = 35,
    /// Sound turned off, the volume glyph struck through (docs/media-player-plan.md M16).
    Muted = 36,
    /// The editor's formatting tools (docs/phone-format-plan.md §2).
    Bold = 37,
    Italic = 38,
    Underline = 39,
    Strikethrough = 40,
    /// Write the document out, the platform's own save glyph.
    Save = 41,
    /// Place a voice call.
    Phone = 42,
    /// Place a video call, or turn the camera back on.
    Video = 43,
    /// The microphone turned off: mute.
    MicOff = 44,
    /// The camera turned off.
    VideoOff = 45,
    /// End a call.
    HangUp = 46,
    /// Mark a message unread: an envelope with a badge.
    MarkUnread = 47,
    /// Put away out of the inbox: an archive box.
    Archive = 48,
}

impl Symbol {
    /// The vocabulary in wire order; the pin below holds it to wire::SYMBOLS.
    pub(crate) const ALL: [Symbol; 48] = {
        use Symbol as S;
        [
            S::Add, S::Remove, S::Delete, S::Edit, S::Done, S::Close, S::Search, S::Settings,
            S::Refresh, S::Info, S::Warning, S::Back, S::Forward, S::More, S::Copy, S::Paste, S::Star,
            S::Lock, S::Person, S::Home, S::Emoji, S::Send, S::Attach, S::Mic, S::ImageMissing,
            S::Play, S::Pause, S::Next, S::Previous, S::Shuffle, S::Repeat, S::RepeatOne, S::Volume,
            S::Queue, S::Favorite, S::Muted, S::Bold, S::Italic, S::Underline, S::Strikethrough,
            S::Save, S::Phone, S::Video, S::MicOff, S::VideoOff, S::HangUp, S::MarkUnread, S::Archive,
        ]
    };

    pub(crate) fn from_wire(n: i64) -> Option<Symbol> {
        Symbol::ALL.iter().copied().find(|s| *s as i64 == n)
    }
}

const _: () = {
    assert!(
        Symbol::ALL.len() == crate::wire::SYMBOLS.len(),
        "the symbol vocabulary grew: add the new concept to Symbol::ALL"
    );
    let mut i = 0;
    while i < Symbol::ALL.len() {
        assert!(Symbol::ALL[i] as u32 == crate::wire::SYMBOLS[i].0, "Symbol::ALL is out of wire order");
        i += 1;
    }
};

/// One entry of an accept list: a closed kind, or a custom format id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accepts<'a> {
    Text,
    Html,
    Image,
    Files,
    /// An app-defined format, by the id it round-trips under. Reaches
    /// every platform's own registry verbatim, so it carries no spaces.
    Custom(&'a str),
}

impl Accepts<'_> {
    fn token(&self) -> &str {
        match self {
            Accepts::Text => "text",
            Accepts::Html => "html",
            Accepts::Image => "image",
            Accepts::Files => "files",
            Accepts::Custom(id) => id,
        }
    }
}

/// A standard-command role (DESIGN.md, Menus): a uniform declaration whose
/// PLACEMENT is each platform's business. The vocabulary is closed — one
/// role names one command per app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuRole {
    /// The app's settings command.
    Settings,
    /// The three standard clipboard commands: they act on the focused
    /// widget and lower to the platform's own command.
    Cut,
    Copy,
    Paste,
    /// The two history commands (docs/undo-plan.md D6): they ask the
    /// focused widget first, and an app opts into its own tier by naming
    /// its steps ([`Tx::undoable`]).
    Undo,
    Redo,
}

impl MenuRole {
    /// The canonical wire spelling the root validates against its
    /// closed vocabulary.
    fn wire(self) -> &'static str {
        match self {
            MenuRole::Settings => "settings",
            MenuRole::Cut => "cut",
            MenuRole::Copy => "copy",
            MenuRole::Paste => "paste",
            MenuRole::Undo => "undo",
            MenuRole::Redo => "redo",
        }
    }
}

/// A just-built action's chain: `enabled`/`icon`/`primary`, plus `shortcut`
/// and `role` where the anchor is a catalog home ([`CatalogHome`]).
/// `primary` and `shortcut` are const-only by signature. Ends with
/// [`ActionRef::id`].
#[must_use = "end the chain with .id() — handlers bind to the item handle"]
pub struct ActionRef<'t, 'b, A: MenuAnchor> {
    tx: &'t mut Tx<'b>,
    item: MenuItemId,
    _anchor: PhantomData<A>,
}

impl<A: MenuAnchor> ActionRef<'_, '_, A> {
    /// Whether the item is enabled (default true): a constant or a
    /// bound Bool signal. Enablement writes never emit anything.
    pub fn enabled(self, src: impl Into<MenuSource<BoolKind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Enabled);
        self
    }

    /// An optional icon (the blob channel): used by phone promotion,
    /// ignored where native menu dress has no icons. Const-only.
    pub fn icon(self, bytes: &[u8]) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Icon, Value::Blob(bytes.into()));
        self
    }

    /// The item's SEMANTIC ICON ([`Symbol`]): the closed concept
    /// vocabulary each backend maps to its own platform's symbol set.
    /// Const-only, beside `icon` — a name for the standard concepts, a
    /// blob for app-specific art.
    pub fn symbol(self, symbol: crate::Symbol) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Symbol, symbol as i64);
        self
    }

    /// The phone-bar promotion hint (default false): promoted actions
    /// become real top-bar actions in catalog preorder, the rest stay
    /// in overflow. INERT on desktops — not a toolbar grammar.
    /// Const-only.
    pub fn primary(self, on: bool) -> Self {
        self.tx.set_menu_prop(self.item, MenuProp::Primary, on);
        self
    }

    /// End the chain: the durable handle, releasing the transaction
    /// borrow.
    pub fn id(self) -> MenuItemId {
        self.item
    }
}

impl<A: CatalogHome> ActionRef<'_, '_, A> {
    /// The action's shortcut. Any ASCII case and modifier order is accepted
    /// and canonicalized here (the binding's ONE parser); policy is judged
    /// at the root. The shortcut is another affordance of the same item: it
    /// fires the SAME `menu_activated` occurrence as a click. Const-only,
    /// window-anchored actions only.
    pub fn shortcut(self, spelling: &str) -> Self {
        let canonical = normalize_shortcut(spelling);
        self.tx
            .set_menu_prop(self.item, MenuProp::Shortcut, canonical);
        self
    }

    /// Declare this action a standard command ([`MenuRole`]). The
    /// declaration is uniform; where it lands is the host's business. One
    /// item per role, judged at the root. The role never invents a chord:
    /// an app that wants Command-comma spells `.shortcut("primary+comma")`.
    /// Const-only, window-anchored actions only.
    pub fn role(self, role: MenuRole) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Role, role.wire());
        self
    }
}

/// A just-built toggle's chain: `enabled`, `checked`, `icon`. Ends with
/// [`ToggleRef::id`].
#[must_use = "end the chain with .id() — handlers bind to the item handle"]
pub struct ToggleRef<'t, 'b, A: MenuAnchor> {
    tx: &'t mut Tx<'b>,
    item: MenuItemId,
    _anchor: PhantomData<A>,
}

impl<A: MenuAnchor> ToggleRef<'_, '_, A> {
    /// Whether the item is enabled (default true): constant or bound.
    pub fn enabled(self, src: impl Into<MenuSource<BoolKind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Enabled);
        self
    }

    /// The toggle's state — the Checkbox contract: a constant or a
    /// signal bound both ways. User flips emit `menu_toggled`;
    /// programmatic writes through the signal are quiet.
    pub fn checked(self, src: impl Into<MenuSource<BoolKind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Checked);
        self
    }

    /// An optional icon (the blob channel). Const-only.
    pub fn icon(self, bytes: &[u8]) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Icon, Value::Blob(bytes.into()));
        self
    }

    /// The item's SEMANTIC ICON ([`Symbol`]): the closed concept
    /// vocabulary each backend maps to its own platform's symbol set.
    /// Const-only, beside `icon` — a name for the standard concepts, a
    /// blob for app-specific art.
    pub fn symbol(self, symbol: crate::Symbol) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Symbol, symbol as i64);
        self
    }

    /// End the chain: the durable handle.
    pub fn id(self) -> MenuItemId {
        self.item
    }
}

/// A toggle's chord, where the anchor is a catalog home: "Show
/// Sidebar" wants its checkmark AND its key, and every desktop toolkit
/// has always allowed both. Same canonicalizer, same root policy, same
/// one occurrence as a click.
impl<A: CatalogHome> ToggleRef<'_, '_, A> {
    /// The toggle's shortcut — see [`ActionRef::shortcut`]. Const-only,
    /// window-anchored.
    pub fn shortcut(self, spelling: &str) -> Self {
        let canonical = normalize_shortcut(spelling);
        self.tx
            .set_menu_prop(self.item, MenuProp::Shortcut, canonical);
        self
    }
}

/// A just-built radio option's chain: `enabled`, `icon`. Options carry
/// no state of their own — selection lives on the group (`value`).
pub struct OptionRef<'t, 'b, A: MenuAnchor> {
    tx: &'t mut Tx<'b>,
    item: MenuItemId,
    _anchor: PhantomData<A>,
}

impl<A: MenuAnchor> OptionRef<'_, '_, A> {
    /// Whether the option is enabled (default true): constant or bound.
    pub fn enabled(self, src: impl Into<MenuSource<BoolKind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Enabled);
        self
    }

    /// An optional icon (the blob channel). Const-only.
    pub fn icon(self, bytes: &[u8]) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Icon, Value::Blob(bytes.into()));
        self
    }

    /// The item's SEMANTIC ICON ([`Symbol`]): the closed concept
    /// vocabulary each backend maps to its own platform's symbol set.
    /// Const-only, beside `icon` — a name for the standard concepts, a
    /// blob for app-specific art.
    pub fn symbol(self, symbol: crate::Symbol) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Symbol, symbol as i64);
        self
    }

    /// End the chain: the durable handle.
    pub fn id(self) -> MenuItemId {
        self.item
    }
}

/// One option's chord, where the anchor is a catalog home: the
/// view-mode pattern (Command-1, Command-2) selects a single option
/// straight from the keyboard, emitting the group's own
/// `menu_value_changed`.
impl<A: CatalogHome> OptionRef<'_, '_, A> {
    /// The option's shortcut — see [`ActionRef::shortcut`]. Const-only,
    /// window-anchored.
    pub fn shortcut(self, spelling: &str) -> Self {
        let canonical = normalize_shortcut(spelling);
        self.tx
            .set_menu_prop(self.item, MenuProp::Shortcut, canonical);
        self
    }
}

/// A just-built menu grouping node's chain (bar-level or nested):
/// `enabled`, `icon`, and the body's result carried along — the
/// [`Widget`] shape. End with [`MenuRef::id`], [`MenuRef::value`] or
/// [`MenuRef::into_parts`].
#[must_use = "end the chain with .id()/.value()/.into_parts() — the handle reopens the menu later"]
pub struct MenuRef<'t, 'b, R = ()> {
    out: R,
    item: MenuItemId,
    tx: &'t mut Tx<'b>,
}

impl<R> MenuRef<'_, '_, R> {
    /// Whether the whole grouping node is enabled (default true):
    /// constant or bound. Disabling a menu disables its subtree on
    /// every platform (the inherited-disabled contract).
    pub fn enabled(self, src: impl Into<MenuSource<BoolKind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Enabled);
        self
    }

    /// An optional icon (the blob channel). Const-only.
    pub fn icon(self, bytes: &[u8]) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Icon, Value::Blob(bytes.into()));
        self
    }

    /// The item's SEMANTIC ICON ([`Symbol`]): the closed concept
    /// vocabulary each backend maps to its own platform's symbol set.
    /// Const-only, beside `icon` — a name for the standard concepts, a
    /// blob for app-specific art.
    pub fn symbol(self, symbol: crate::Symbol) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Symbol, symbol as i64);
        self
    }

    /// A top-level window menu whose items the bar above a software
    /// keyboard carries while a textarea is edited; inert where there is no
    /// software keyboard (docs/phone-format-plan.md §2). Top-level window
    /// menus only (root-checked). Const-only.
    pub fn keyboard_bar(self, on: bool) -> Self {
        self.tx.set_menu_prop(self.item, MenuProp::KeyboardBar, on);
        self
    }

    /// End the chain: the durable handle — what [`Tx::menu`] reopens.
    pub fn id(self) -> MenuItemId {
        self.item
    }

    /// End the chain with the BODY's own result — what the closure
    /// returned.
    pub fn value(self) -> R {
        self.out
    }

    /// End the chain keeping the body's result too.
    pub fn into_parts(self) -> (MenuItemId, R) {
        (self.item, self.out)
    }
}

/// A just-built radio group's chain: `value` (chain it AFTER the body
/// so the index has options to address), `enabled`, `icon`, and the
/// body's result as `out`.
#[must_use = "end the chain with .id()/.into_parts() — on_menu_select binds to the group handle"]
pub struct RadioGroupRef<'t, 'b, R = ()> {
    out: R,
    item: MenuItemId,
    tx: &'t mut Tx<'b>,
}

impl<R> RadioGroupRef<'_, '_, R> {
    /// The selected option index (0-based, in option declaration
    /// order) — the Choice contract: a constant or a signal bound both
    /// ways. User picks emit `menu_value_changed`; programmatic writes
    /// are quiet. Named for the prop, not the wire, because
    /// [`RadioGroupRef::value`] is the chain family's body terminal.
    pub fn selected(self, src: impl Into<MenuSource<F64Kind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Value);
        self
    }

    /// Whether the group is enabled (default true): constant or bound.
    pub fn enabled(self, src: impl Into<MenuSource<BoolKind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Enabled);
        self
    }

    /// An optional icon (the blob channel). Const-only.
    pub fn icon(self, bytes: &[u8]) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Icon, Value::Blob(bytes.into()));
        self
    }

    /// The item's SEMANTIC ICON ([`Symbol`]): the closed concept
    /// vocabulary each backend maps to its own platform's symbol set.
    /// Const-only, beside `icon` — a name for the standard concepts, a
    /// blob for app-specific art.
    pub fn symbol(self, symbol: crate::Symbol) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Symbol, symbol as i64);
        self
    }

    /// End the chain: the durable handle [`Messages::on_menu_select`]
    /// binds to.
    pub fn id(self) -> MenuItemId {
        self.item
    }

    /// End the chain with the BODY's own result — what the closure
    /// returned.
    pub fn value(self) -> R {
        self.out
    }

    /// End the chain keeping the body's result too.
    pub fn into_parts(self) -> (MenuItemId, R) {
        (self.item, self.out)
    }
}

/// The reopening chain for a RETAINED item ([`Tx::menu`]): every
/// mutable prop, each judged by the root against the item's kind and
/// anchor (the dynamic tier — [`Tx::set_menu_prop`] is the floor it
/// rides), plus [`MenuItemRef::append`]/[`MenuItemRef::options`] for
/// the append-at-any-time discipline on grouping nodes.
pub struct MenuItemRef<'t, 'b> {
    tx: &'t mut Tx<'b>,
    item: MenuItemId,
}

impl<'t, 'b> MenuItemRef<'t, 'b> {
    /// Rename the item: constant text or a bound Str signal. Label
    /// writes never emit anything.
    pub fn label(self, src: impl Into<MenuSource<StrKind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Label);
        self
    }

    /// Whether the item is enabled: constant or bound.
    pub fn enabled(self, src: impl Into<MenuSource<BoolKind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Enabled);
        self
    }

    /// A toggle's state (toggle items only — root-checked). The
    /// programmatic write is configuration: QUIET, no `menu_toggled`
    /// echo (the echo doctrine).
    pub fn checked(self, src: impl Into<MenuSource<BoolKind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Checked);
        self
    }

    /// A radio group's selected option index (radio groups only —
    /// root-checked). QUIET, like `checked`; named as on
    /// [`RadioGroupRef::selected`].
    pub fn selected(self, src: impl Into<MenuSource<F64Kind>>) -> Self {
        src.into().apply(&mut *self.tx, self.item, MenuProp::Value);
        self
    }

    /// The item's icon (the blob channel). Const-only.
    pub fn icon(self, bytes: &[u8]) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Icon, Value::Blob(bytes.into()));
        self
    }

    /// The item's SEMANTIC ICON ([`Symbol`]): the closed concept
    /// vocabulary each backend maps to its own platform's symbol set.
    /// Const-only, beside `icon` — a name for the standard concepts, a
    /// blob for app-specific art.
    pub fn symbol(self, symbol: crate::Symbol) -> Self {
        self.tx
            .set_menu_prop(self.item, MenuProp::Symbol, symbol as i64);
        self
    }

    /// The phone-bar promotion hint (actions only — root-checked).
    /// Flipping it recomputes the promoted set deterministically.
    pub fn primary(self, on: bool) -> Self {
        self.tx.set_menu_prop(self.item, MenuProp::Primary, on);
        self
    }

    /// The action's shortcut (window-anchored actions only — the root
    /// knows the retained item's anchor and judges). Normalized here,
    /// like [`ActionRef::shortcut`]; a re-set replaces the item's
    /// previous spelling.
    pub fn shortcut(self, spelling: &str) -> Self {
        let canonical = normalize_shortcut(spelling);
        self.tx
            .set_menu_prop(self.item, MenuProp::Shortcut, canonical);
        self
    }

    /// Reopen a retained `menu` grouping node and append more children —
    /// the terminal of the chain, returning the body's result. The root
    /// re-validates each appended subtree in the retained item's real
    /// anchor context (depth, shortcuts, duplicates).
    pub fn append<R>(self, body: impl FnOnce(&mut MenuItems<'_, 'b, AnyAnchor>) -> R) -> R {
        let mut children = MenuItems {
            tx: self.tx,
            slot: ItemSlot::Parent(self.item),
            roots: Vec::new(),
            _anchor: PhantomData,
        };
        body(&mut children)
    }

    /// Reopen a retained `radio_group` and append more options — the
    /// option-flavored terminal.
    pub fn options<R>(self, body: impl FnOnce(&mut RadioOptions<'_, 'b, AnyAnchor>) -> R) -> R {
        let mut options = RadioOptions {
            tx: self.tx,
            group: self.item,
            _anchor: PhantomData,
        };
        body(&mut options)
    }
}

/// A context catalog built free of any anchor ([`Tx::context_catalog`]) for
/// a template node. It moves INTO [`Tpl::context_menu`], so attaching the
/// same catalog twice is a compile error:
///
/// ```compile_fail
/// fn zone_rule(
///     t: &mut kaya::Tpl<'_, '_>,
///     a: kaya::TemplateNodeId,
///     b: kaya::TemplateNodeId,
///     catalog: kaya::ContextCatalog,
/// ) {
///     t.context_menu(a, catalog);
///     t.context_menu(b, catalog); // moved: one catalog, one anchor
/// }
/// ```
#[must_use = "a context catalog attaches nowhere until Tpl::context_menu"]
pub struct ContextCatalog {
    roots: Vec<MenuItemId>,
}

/// A template body under declaration: the same creation vocabulary, but ids
/// come from the template-node space and nothing renders until data stamps
/// the blueprint. Occurrences from stamped copies name these node ids plus
/// the copy's key path.
pub struct Tpl<'a, 'b> {
    tx: &'a mut Tx<'b>,
}

impl<'b> Tpl<'_, 'b> {
    pub fn widget(&mut self, kind: WidgetKind) -> TemplateNodeId {
        let id = self.tx.ctx.alloc_node();
        self.tx.ops.push(TxOp::CreateWidget {
            id: WidgetId(id.0),
            kind,
        });
        self.tx.auto_parent(id.0);
        id
    }

    pub fn set(&mut self, node: TemplateNodeId, prop: Prop, value: impl Into<Value>) {
        self.tx.ops.push(TxOp::SetProperty {
            widget: WidgetId(node.0),
            prop,
            value: PropValue::Const(value.into()),
        });
    }

    pub fn bind(&mut self, node: TemplateNodeId, prop: Prop, signal: SignalId) {
        self.tx.ops.push(TxOp::SetProperty {
            widget: WidgetId(node.0),
            prop,
            value: PropValue::Signal(signal),
        });
    }

    /// Bind a property to the element of the enclosing For, `level`
    /// Fors up (0 = nearest) — the scalar (one-field) case, field 0.
    /// Record collections bind through bind_field.
    pub fn bind_element(&mut self, node: TemplateNodeId, prop: Prop, level: u32) {
        self.tx.ops.push(TxOp::SetProperty {
            widget: WidgetId(node.0),
            prop,
            value: PropValue::Element { level, field: 0 },
        });
    }

    /// Bind a property to one field of the element of the enclosing
    /// For. The prop token and the field token share a value kind, so a
    /// Bool field on a Str property is a compile error — the earliest
    /// of the three agreeing layers (the scene re-checks at declaration,
    /// the setters at write).
    pub fn bind_field<K: ValueKind>(
        &mut self,
        node: TemplateNodeId,
        prop: PropToken<K>,
        level: u32,
        field: Field<K>,
    ) {
        self.tx.ops.push(TxOp::SetProperty {
            widget: WidgetId(node.0),
            prop: prop.prop,
            value: PropValue::Element {
                level,
                field: field.index,
            },
        });
    }

    pub fn add_child(&mut self, parent: TemplateNodeId, child: TemplateNodeId) {
        self.tx.ops.push(TxOp::AddChild {
            parent: WidgetId(parent.0),
            child: WidgetId(child.0),
        });
    }

    /// One arm boundary, emitted by the generated eliminators — the
    /// records that follow are the named constructor's blueprint.
    /// Hidden because reaching it outside a cases record would be a
    /// partial eliminator with only the scene's runtime check behind
    /// it; the record form makes the compiler hold totality.
    #[doc(hidden)]
    pub fn case_arm(&mut self, variant: u32) {
        self.tx.ops.push(TxOp::VariantCase { variant });
    }

    /// The template flavor of the container sugar: the body's
    /// constructors parent into it ambiently.
    pub fn row<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> (TemplateNodeId, R) {
        self.container_of(WidgetKind::Row, body)
    }

    pub fn column<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> (TemplateNodeId, R) {
        self.container_of(WidgetKind::Column, body)
    }

    /// A stamped layers container, the blueprint twin of [`Tx::layers`].
    pub fn layers<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> (TemplateNodeId, R) {
        self.container_of(WidgetKind::Layers, body)
    }

    fn container_of<R>(
        &mut self,
        kind: WidgetKind,
        body: impl FnOnce(&mut Self) -> R,
    ) -> (TemplateNodeId, R) {
        let parent = self.widget(kind);
        self.tx.parents.push(parent.0);
        let out = body(self);
        self.tx.parents.pop();
        (parent, out)
    }

    /// A label bound to any addressable source: a constant, a signal,
    /// or a field of the enclosing element.
    pub fn label(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Label);
        self.apply_source(n, Prop::Text, src.into().inner);
        n
    }

    /// A label wearing the heading role — the h1 tradition, stamped.
    pub fn heading(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        let n = self.label(src);
        self.role(n, crate::Role::Heading);
        n
    }

    /// A label wearing the caption role — the footnote under the
    /// content it explains, stamped.
    pub fn caption(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        let n = self.label(src);
        self.role(n, crate::Role::Caption);
        n
    }

    /// A checkbox bound to any addressable source.
    pub fn checkbox(&mut self, src: impl Into<TplSource<BoolKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Checkbox);
        self.apply_source(n, Prop::Checked, src.into().inner);
        n
    }

    /// A date picker whose VALUE comes from a source — a constant per
    /// copy, a signal, or the row's own `Date` field (docs/datetime-plan.md
    /// D10). Committed picks arrive as `InstanceDateChanged` naming this
    /// node and the copy's key path.
    pub fn date_picker(&mut self, src: impl Into<TplSource<DateKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::DatePicker);
        self.apply_source(n, Prop::Date, src.into().inner);
        n
    }

    /// A time picker whose value comes from a source.
    pub fn time_picker(&mut self, src: impl Into<TplSource<TimeKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::TimePicker);
        self.apply_source(n, Prop::Time, src.into().inner);
        n
    }

    /// A colour picker whose value comes from a source, the row's own
    /// `Color` field included (docs/color-picker-plan.md §2).
    pub fn color_picker(&mut self, src: impl Into<TplSource<ColorKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::ColorPicker);
        self.apply_source(n, Prop::Color, src.into().inner);
        n
    }

    /// A video view per stamped copy, showing the row's own player field
    /// (docs/media-plan.md §7b): a player is shown by one view at a time,
    /// and a row whose player is released shows nothing. Its visibility
    /// arrives through `on_visibility_node`.
    pub fn video(&mut self, src: impl Into<TplSource<PlayerKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Video);
        self.apply_source(n, Prop::Player, src.into().inner);
        n
    }

    /// A button whose caption comes from any addressable source — a
    /// constant per stamped copy, a signal, or the element's own field.
    /// Clicks on a stamped copy arrive as `InstanceButtonClicked`,
    /// naming this node plus the copy's key path.
    pub fn button(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Button);
        self.apply_source(n, Prop::Text, src.into().inner);
        n
    }

    /// A single-line text field per stamped copy. UNCONTROLLED, which is
    /// why this takes nothing: the copy owns its text, edits arrive as
    /// `InstanceTextChanged` naming this node and the copy's key path. Use
    /// [`Self::entry_bound`] when each copy should START from its row's own
    /// data.
    pub fn entry(&mut self) -> TemplateNodeId {
        self.widget(WidgetKind::Entry)
    }

    /// An entry whose INITIAL text comes from any addressable source —
    /// a constant, a signal, or the row's own field. The uncontrolled
    /// contract is unchanged: this seeds the copy, the user owns it
    /// afterwards. (The live zone has no twin for this because a live
    /// widget has no row to read.)
    pub fn entry_bound(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Entry);
        self.apply_source(n, Prop::Text, src.into().inner);
        n
    }

    /// A multi-line editor per stamped copy — the entry's contract over
    /// the platform's real multi-line control.
    pub fn textarea(&mut self) -> TemplateNodeId {
        self.widget(WidgetKind::Textarea)
    }

    /// Every stamped symbol button draws its title beside the glyph
    /// (docs/composer-plan.md §2).
    pub fn titled(&mut self, node: TemplateNodeId) {
        self.apply_source(node, Prop::Titled, SourceInner::Const(Value::Bool(true)));
    }

    /// A stamped textarea that submits on Return (docs/submit-plan.md S2).
    pub fn submits(&mut self, node: TemplateNodeId) {
        self.apply_source(node, Prop::Submits, SourceInner::Const(Value::Bool(true)));
    }

    /// A textarea seeded from any addressable source; [`Self::entry_bound`]'s
    /// reasoning, one kind over.
    pub fn textarea_bound(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Textarea);
        self.apply_source(n, Prop::Text, src.into().inner);
        n
    }

    /// A rich textarea per stamped copy whose document is a `Document`
    /// FIELD of the row (docs/rich-text-plan.md §19): `rich` first, then the
    /// bound document, which the core turns into set_rich_text per copy; the
    /// user's edits fold into the row's field as a live widget's fold into
    /// its mirror, and the app writes a copy's document by patching the row.
    pub fn textarea_rich_bound(&mut self, src: impl Into<TplSource<BlobKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Textarea);
        self.apply_source(n, Prop::Rich, SourceInner::Const(Value::Bool(true)));
        let inner = src.into().inner;
        if let SourceInner::Field(field) = &inner {
            if let Some(collection) = self.tx.ctx.open_fors.borrow().last().copied() {
                self.tx.ctx.document_binds.borrow_mut().insert(n.0, (collection, *field));
            }
        }
        self.apply_source(n, Prop::Document, inner);
        n
    }

    /// A search field per stamped copy (docs/search-plan.md), the entry's
    /// uncontrolled contract under the platform's search chrome.
    pub fn search(&mut self) -> TemplateNodeId {
        self.widget(WidgetKind::Search)
    }

    /// A number field per stamped copy, its value from a source
    /// (docs/number-field-plan.md); commits arrive as
    /// `InstanceValueCommitted` naming this node and the copy's key path.
    pub fn number_field(&mut self, src: impl Into<TplSource<F64Kind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::NumberField);
        self.apply_source(n, Prop::Value, src.into().inner);
        n
    }

    /// A search field seeded from any addressable source;
    /// [`Self::entry_bound`]'s reasoning, one kind over.
    pub fn search_bound(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Search);
        self.apply_source(n, Prop::Text, src.into().inner);
        n
    }

    /// A secure field per stamped copy (docs/secure-entry-plan.md).
    pub fn secure_field(&mut self) -> TemplateNodeId {
        self.widget(WidgetKind::SecureField)
    }

    /// A secure field seeded from any addressable source;
    /// [`Self::entry_bound`]'s reasoning, one kind over.
    pub fn secure_field_bound(&mut self, src: impl Into<TplSource<StrKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::SecureField);
        self.apply_source(n, Prop::Text, src.into().inner);
        n
    }

    /// A vertical scroll viewport over exactly one child, per copy.
    pub fn scroll<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> (TemplateNodeId, R) {
        self.container_of(WidgetKind::Scroll, body)
    }

    /// A grid laying each copy's children row-major into `columns`
    /// columns. The column count describes the PROTOTYPE, so it is a
    /// constant rather than a source — every stamped copy has the same
    /// shape, and only the values inside it vary.
    pub fn grid<R>(
        &mut self,
        columns: usize,
        body: impl FnOnce(&mut Self) -> R,
    ) -> (TemplateNodeId, R) {
        let (node, out) = self.container_of(WidgetKind::Grid, body);
        self.set(node, Prop::Columns, columns as f64);
        (node, out)
    }

    /// A LABELLED ROW in the template zone (docs/forms-plan.md): `label`
    /// names the one control the body declares, an optional trailing
    /// button after it.
    pub fn labeled<R>(
        &mut self,
        label: impl Into<TplSource<StrKind>>,
        body: impl FnOnce(&mut Self) -> R,
    ) -> (TemplateNodeId, R) {
        let label = label.into();
        self.container_of(WidgetKind::Labeled, |t| {
            t.label(label);
            body(t)
        })
    }

    /// An EXPANDER in the template zone (docs/expander-plan.md K10): its
    /// `expanded` binds a Bool field of the row, which the app writes the
    /// user's toggle back into, since a re-stamped copy reads its row.
    pub fn expander<R>(
        &mut self,
        text: impl Into<TplSource<StrKind>>,
        expanded: impl Into<TplSource<BoolKind>>,
        body: impl FnOnce(&mut Self) -> R,
    ) -> (TemplateNodeId, R) {
        let (node, out) = self.container_of(WidgetKind::Expander, body);
        self.apply_source(node, Prop::Text, text.into().inner);
        self.apply_source(node, Prop::Expanded, expanded.into().inner);
        (node, out)
    }

    /// A stamped expander's second header line, the blueprint twin of
    /// [`Tx::summary`].
    pub fn summary(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::Summary, src.into().inner);
    }

    /// A stamped button's or expander's glyph, constant or a row's Symbol field
    /// (docs/media-player-plan.md M16 (21)).
    pub fn symbol(&mut self, node: TemplateNodeId, src: impl Into<TplSource<SymbolKind>>) {
        self.apply_source(node, Prop::Symbol, src.into().inner);
    }

    /// A spacer: an empty grown column, the same pure sugar the live
    /// zone spells (no new vocabulary reaches a backend).
    pub fn spacer(&mut self) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Column);
        self.set(n, Prop::Grow, 1.0);
        n
    }

    /// A progress bar whose fraction comes from any addressable source —
    /// the per-row case this zone exists for (`t.progress(row.done)`).
    pub fn progress(&mut self, src: impl Into<TplSource<F64Kind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Progress);
        self.apply_source(n, Prop::Value, src.into().inner);
        n
    }

    /// A progress bar in the platform's activity mode: no fraction, so
    /// nothing to source.
    pub fn progress_indeterminate(&mut self) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Progress);
        self.set(n, Prop::Indeterminate, true);
        n
    }

    /// A stamped copy's cross-axis stretch (docs/layout-knobs-plan.md §1).
    pub fn fill(&mut self, node: TemplateNodeId, on: bool) {
        self.set(node, Prop::Fill, on);
    }

    /// A stamped container's cross-axis child placement, the blueprint twin
    /// of [`Tx::align`] (docs/flex-shrink-plan.md §9: R5's centre holds
    /// unless the app says otherwise, and until this a collection's row
    /// could not).
    pub fn align(&mut self, node: TemplateNodeId, align: Align) {
        self.set(node, Prop::Align, align.wire());
    }

    /// A stamped container filled with a platform tint, the blueprint twin
    /// of [`Tx::filled`] — a chat thread's bubbles are stamped rows.
    pub fn filled(&mut self, node: TemplateNodeId, tint: Tint) {
        self.set(node, Prop::Filled, tint.wire());
    }

    /// A stamped container's gradient ground, the blueprint twin of
    /// [`Tx::ground_gradient`]; a row field gives each copy its album's colour.
    pub fn ground_gradient(&mut self, node: TemplateNodeId, src: impl Into<TplSource<ColorKind>>) {
        self.set(node, Prop::Ground, crate::wire::GROUND_GRADIENT);
        self.apply_source(node, Prop::Color, src.into().inner);
    }

    /// A stamped container filled with its row's own colour, the blueprint
    /// twin of [`Tx::filled_color`] (docs/looks-plan.md §3.2).
    pub fn filled_color(&mut self, node: TemplateNodeId, src: impl Into<TplSource<ColorKind>>) {
        self.set(node, Prop::Filled, i64::from(crate::wire::TINT_COLOR));
        self.apply_source(node, Prop::Color, src.into().inner);
    }

    /// A stamped container's image ground, the blueprint twin of [`Tx::ground_image`].
    pub fn ground_image(&mut self, node: TemplateNodeId, src: impl Into<TplSource<BlobKind>>) {
        self.set(node, Prop::Ground, crate::wire::GROUND_IMAGE);
        self.apply_source(node, Prop::Source, src.into().inner);
    }

    /// A stamped image's clip, the blueprint twin of [`Tx::shape`].
    pub fn shape(&mut self, node: TemplateNodeId, shape: Shape) {
        self.set(node, Prop::Shape, shape.wire());
    }

    /// A stamped overlay's position, the blueprint twin of [`Tx::place`].
    pub fn place(&mut self, node: TemplateNodeId, place: Place) {
        self.set(node, Prop::Place, place.wire());
    }

    /// A stamped label's tint, the blueprint twin of [`Tx::tint`].
    pub fn tint(&mut self, node: TemplateNodeId, src: impl Into<TplSource<TintKind>>) {
        self.apply_source(node, Prop::Tint, src.into().inner);
    }

    /// A stamped label's most lines, the rest truncated with the platform's
    /// ellipsis (docs/media-player-plan.md M16 (2)); [`Tx::max_lines`]'s twin.
    pub fn max_lines(&mut self, node: TemplateNodeId, lines: u32) {
        self.set(node, Prop::MaxLines, f64::from(lines));
    }

    /// A stamped label's, entry's or textarea's monospaced face, the
    /// blueprint twin of [`Tx::monospaced`].
    pub fn monospaced(&mut self, node: TemplateNodeId, on: bool) {
        self.set(node, Prop::Monospaced, on);
    }

    /// A stamped text kind's installed family, the blueprint twin of [`Tx::family`].
    pub fn family(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::Family, src.into().inner);
    }

    /// A stamped text kind's multiple of the platform's size, the blueprint
    /// twin of [`Tx::text_scale`].
    pub fn text_scale(&mut self, node: TemplateNodeId, scale: f64) {
        self.set(node, Prop::TextScale, scale);
    }

    /// A stamped text kind's face weight, the blueprint twin of [`Tx::font_weight`].
    pub fn font_weight(&mut self, node: TemplateNodeId, weight: u16) {
        self.set(node, Prop::FontWeight, f64::from(weight));
    }

    /// A stamped text kind's slope, the blueprint twin of [`Tx::font_italic`].
    pub fn font_italic(&mut self, node: TemplateNodeId, on: bool) {
        self.set(node, Prop::FontItalic, on);
    }

    /// A stamped text kind's face width, the blueprint twin of [`Tx::font_width`].
    pub fn font_width(&mut self, node: TemplateNodeId, width: u8) {
        self.set(node, Prop::FontWidth, f64::from(width));
    }

    /// A stamped container's selected surface, the blueprint twin of [`Tx::selected`].
    pub fn selected(&mut self, node: TemplateNodeId, src: impl Into<TplSource<BoolKind>>) {
        self.apply_source(node, Prop::Selected, src.into().inner);
    }

    /// A stamped copy not drawn and taking no space, the blueprint twin of
    /// [`Tx::hidden`]; bound to a row's field, each copy hides on its own.
    pub fn hidden(&mut self, node: TemplateNodeId, src: impl Into<TplSource<BoolKind>>) {
        self.apply_source(node, Prop::Hidden, src.into().inner);
    }

    /// Every stamped copy of this container takes a click as a whole, `f`
    /// handed the copy's key path (docs/styling-pass-plan.md Y4).
    pub fn on_activate<M: 'static>(
        &mut self,
        node: TemplateNodeId,
        msgs: &Messages<M>,
        f: impl Fn(Path) -> M + 'static,
    ) {
        msgs.register_activate_node(node, f);
        self.set(node, Prop::Activatable, true);
    }

    /// The user picked a stamped copy of this container, `f` handed the
    /// copy's key path (docs/styling-pass-plan.md Y4, AMENDED 2026-10-17).
    pub fn on_select<M: 'static>(
        &mut self,
        node: TemplateNodeId,
        msgs: &Messages<M>,
        f: impl Fn(Path) -> M + 'static,
    ) {
        msgs.register_select_node(node, f);
        self.set(node, Prop::Activatable, true);
    }

    /// A stamped image's bound, the blueprint twin of [`Tx::max_width`].
    pub fn max_width(&mut self, node: TemplateNodeId, points: f64) {
        self.set(node, Prop::MaxWidth, points);
    }

    /// A stamped video view's fit or image's box, the blueprint twin of
    /// [`Tx::video_fit`].
    pub fn fit(&mut self, node: TemplateNodeId, fit: crate::protocol::Fit) {
        self.set(node, Prop::Fit, media::fit_wire(fit));
    }

    /// A stamped image's phase, the blueprint twin of [`Tx::phase`]; a row
    /// field gives each copy its own, and a copy realized `Loading` with no
    /// bytes reaches [`Messages::on_needed_node`] (docs/network-images-plan.md N8).
    pub fn phase(&mut self, node: TemplateNodeId, src: impl Into<TplSource<ImagePhaseKind>>) {
        self.apply_source(node, Prop::Phase, src.into().inner);
    }

    /// A stamped field's content type, the blueprint twin of [`Tx::content_type`].
    pub fn content_type(&mut self, node: TemplateNodeId, content: crate::protocol::ContentType) {
        self.set(node, Prop::ContentType, content.wire());
    }

    /// Whether a stamped secure field shows its text, the blueprint twin of
    /// [`Tx::revealed`]; a row field gives each copy its own.
    pub fn revealed(&mut self, node: TemplateNodeId, src: impl Into<TplSource<BoolKind>>) {
        self.apply_source(node, Prop::Revealed, src.into().inner);
    }

    /// A stamped secure field's own toggle, the blueprint twin of
    /// [`Tx::revealable`]; each flip reaches [`Messages::on_toggle_node`].
    pub fn revealable(&mut self, node: TemplateNodeId) {
        self.apply_source(node, Prop::Revealable, SourceInner::Const(Value::Bool(true)));
    }

    /// A stamped video view's box ratio, the blueprint twin of
    /// [`Tx::video_aspect`].
    pub fn aspect(&mut self, node: TemplateNodeId, width: i32, height: i32) {
        self.set(node, Prop::Aspect, crate::protocol::Aspect::pack(width.into(), height.into()));
    }

    /// A stamped image's bound, the blueprint twin of [`Tx::max_height`].
    pub fn max_height(&mut self, node: TemplateNodeId, points: f64) {
        self.set(node, Prop::MaxHeight, points);
    }

    /// A stamped grid's auto columns at a floor (docs/layout-knobs-plan.md §3).
    pub fn columns_auto(&mut self, node: TemplateNodeId, min_width: f64) {
        self.set(node, Prop::Columns, 0.0);
        self.set(node, Prop::MinColumnWidth, min_width);
    }

    /// A stamped row that flows (docs/layout-knobs-plan.md §2).
    pub fn wrap(&mut self, node: TemplateNodeId, on: bool) {
        self.set(node, Prop::Wrap, on);
    }

    /// A slider over `min..max` whose POSITION comes from a source. The
    /// range describes the prototype and is constant; the position is
    /// the part that varies per row. Moves arrive as
    /// `InstanceValueChanged` naming this node and the copy's key path.
    pub fn slider(
        &mut self,
        min: f64,
        max: f64,
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Slider);
        self.set(n, Prop::Min, min);
        self.set(n, Prop::Max, max);
        self.apply_source(n, Prop::Value, src.into().inner);
        n
    }

    /// A stamped range whose thumbs come from two sources, a row's own
    /// fields being the point (a clip's trim in and out; docs/range-plan.md
    /// §2). Moves arrive as `InstanceRangeChanged` with the copy's keys.
    pub fn range(
        &mut self,
        min: f64,
        max: f64,
        low: impl Into<TplSource<F64Kind>>,
        high: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Range);
        self.set(n, Prop::Min, min);
        self.set(n, Prop::Max, max);
        self.apply_source(n, Prop::Low, low.into().inner);
        self.apply_source(n, Prop::High, high.into().inner);
        n
    }

    /// A stamped range's least gap (docs/range-plan.md §2), constant
    /// across the copies.
    pub fn min_gap(&mut self, node: TemplateNodeId, gap: f64) {
        self.set(node, Prop::MinGap, gap);
    }

    /// What a stamped range's thumbs speak (docs/range-plan.md §8 ruling 2).
    pub fn low_label(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::LowLabel, src.into().inner);
    }

    pub fn high_label(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::HighLabel, src.into().inner);
    }

    /// A dropdown over its options, with the SELECTED INDEX from a source.
    /// The options are label children of the prototype, so every copy
    /// offers the same list and only the choice varies — a per-row option
    /// list would need a collection inside the choice widget, which the
    /// scene rejects (labels only; docs/sugar-pass-plan.md §2).
    pub fn select(
        &mut self,
        options: &[&str],
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        self.choice(WidgetKind::Select, options, src.into().inner)
    }

    /// A radio group: [`Self::select`]'s contract in its inline
    /// presentation — same option children, same index semantics.
    pub fn radio(
        &mut self,
        options: &[&str],
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        self.choice(WidgetKind::Radio, options, src.into().inner)
    }

    /// A segmented control: [`Self::select`]'s contract as a strip
    /// (docs/segmented-plan.md G9).
    pub fn segmented(
        &mut self,
        segments: &[&str],
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        self.choice(WidgetKind::Segmented, segments, src.into().inner)
    }

    /// A segmented control of symbol segments (docs/segmented-plan.md G3).
    pub fn segmented_symbols(
        &mut self,
        segments: &[(&str, crate::Symbol)],
        src: impl Into<TplSource<F64Kind>>,
    ) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Segmented);
        self.tx.parents.push(n.0);
        for (name, symbol) in segments {
            let label = self.widget(WidgetKind::Label);
            self.set(label, Prop::Text, *name);
            self.set(label, Prop::Symbol, *symbol as i64);
        }
        self.tx.parents.pop();
        self.apply_source(n, Prop::Value, src.into().inner);
        n
    }

    fn choice(
        &mut self,
        kind: WidgetKind,
        options: &[&str],
        src: SourceInner,
    ) -> TemplateNodeId {
        let n = self.widget(kind);
        self.tx.parents.push(n.0);
        for option in options {
            let label = self.widget(WidgetKind::Label);
            self.set(label, Prop::Text, *option);
        }
        self.tx.parents.pop();
        self.apply_source(n, Prop::Value, src);
        n
    }

    /// An image from any addressable source, INCLUDING the row's own
    /// blob field — each copy showing its own picture, which is what a
    /// list of anything with a thumbnail wants. Swift, C# and Java had
    /// shipped this and Rust could not spell it, for want of
    /// [`BlobKind`] alone (docs/sugar-pass-plan.md S4).
    pub fn image(&mut self, src: impl Into<TplSource<BlobKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Image);
        self.apply_source(n, Prop::Source, src.into().inner);
        n
    }

    /// A stamped icon, its symbol constant or a row's Symbol field, the
    /// blueprint twin of [`Tx::icon`] (docs/looks-plan.md §3.1).
    pub fn icon(&mut self, src: impl Into<TplSource<SymbolKind>>) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Icon);
        self.apply_source(n, Prop::Symbol, src.into().inner);
        n
    }

    /// A canvas per stamped copy — a sparkline in a table cell, which is
    /// the case set_drawing grew its keys-first addressing for
    /// (docs/canvas-plan.md §3.1). The drawing is declared with the node,
    /// so every copy is born with it; `Tx::draw_at` re-declares one
    /// copy's afterwards.
    pub fn canvas(&mut self, viewbox: Viewbox, body: impl FnOnce(&mut Draw)) -> TemplateNodeId {
        let n = self.widget(WidgetKind::Canvas);
        let mut d = Draw { viewbox, ops: Vec::new() };
        body(&mut d);
        self.tx.ops.push(TxOp::SetDrawing {
            widget: WidgetId(n.0),
            viewbox: (viewbox.0, viewbox.1),
            path: Vec::new(),
            ops: d.ops,
        });
        n
    }

    /// A stamped copy's accessibility IDENTIFIER, from any addressable
    /// source. A CONST gives every copy the same key, which is legal
    /// (docs/tpl-props-plan.md), but `expect_ax` — the one verb that goes
    /// through the authored id into the platform's real tree — REFUSES a
    /// duplicated id rather than guessing. Copies automation must tell
    /// apart want a sourced id, the row's own field.
    pub fn a11y_id(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::A11yId, src.into().inner);
    }

    pub fn format(&mut self, node: TemplateNodeId, format: crate::fmt::NumberFormat) {
        self.set(node, Prop::Format, format.wire());
    }

    /// A stamped slider's granularity (docs/slider-plan.md S1): constant
    /// across the copies, like the range.
    pub fn step(&mut self, node: TemplateNodeId, step: f64) {
        self.set(node, Prop::Step, step);
    }

    /// A stamped number field's bounds (docs/number-field-plan.md §2),
    /// constant across the copies.
    pub fn min(&mut self, node: TemplateNodeId, min: f64) {
        self.set(node, Prop::Min, min);
    }

    pub fn max(&mut self, node: TemplateNodeId, max: f64) {
        self.set(node, Prop::Max, max);
    }

    /// A stamped colour picker's translucency (docs/color-picker-plan.md §3
    /// rule 3), constant across the copies.
    pub fn alpha(&mut self, node: TemplateNodeId, on: bool) {
        self.set(node, Prop::Alpha, on);
    }

    /// A stamped slider's tick spacing (docs/slider-plan.md S5).
    pub fn tick_spacing(&mut self, node: TemplateNodeId, spacing: f64) {
        self.set(node, Prop::TickSpacing, spacing);
    }

    /// A stamped copy's SPOKEN accessibility label, from any addressable
    /// source — the row's own field being the point
    /// (docs/tpl-props-plan.md P3).
    pub fn a11y_label(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::A11yLabel, src.into().inner);
    }

    /// A stamped copy's help text, from any addressable source — the row's
    /// own field being the point (docs/tooltip-plan.md T1).
    pub fn help(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::Help, src.into().inner);
    }

    /// A stamped field's prompt, from any addressable source
    /// (docs/search-plan.md S3).
    pub fn placeholder(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::Placeholder, src.into().inner);
    }

    /// A stamped link label's destination (docs/tasks-s2-plan.md T3).
    pub fn href(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::Href, src.into().inner);
    }

    /// What activating a stamped copy does. The root admits this on the
    /// activation kinds alone and a misuse dies at DECLARE time in its own
    /// words, which is why there is no type-level wall here (scene.rs,
    /// check_prop's A11yHint arm).
    pub fn a11y_hint(&mut self, node: TemplateNodeId, src: impl Into<TplSource<StrKind>>) {
        self.apply_source(node, Prop::A11yHint, src.into().inner);
    }

    /// What every stamped copy accepts from a paste; const only. Without
    /// it, `on_paste_node` registers a handler that can never fire
    /// (docs/tpl-props-plan.md §1).
    pub fn accepts(&mut self, node: TemplateNodeId, kinds: &[crate::Accepts<'_>]) {
        let list: Vec<&str> = kinds.iter().map(|k| k.token()).collect();
        self.set(node, Prop::Accepts, list.join(" ").as_str());
    }

    /// Every stamped copy of `node` drags this payload, each
    /// representation a constant or the row's own field (docs/dnd-plan.md
    /// §4); one copy's override is [`Tx::draggable_at`] after its insert.
    pub fn draggable(&mut self, node: TemplateNodeId) -> TplDragRef<'_, 'b> {
        TplDragRef {
            tx: self.tx,
            node,
            clip: crate::protocol::Clip::default(),
            text_field: None,
            html_field: None,
            image_field: None,
            custom_fields: Vec::new(),
            operations: 0,
        }
    }

    /// Every stamped copy of `node` receives drops with these operations,
    /// taking what the template's `accepts` names; the landing arrives
    /// through `on_drop_node` with the copy's keys.
    pub fn drop_target(&mut self, node: TemplateNodeId, ops: &[Op]) {
        self.tx.ops.push(TxOp::SetDropTarget {
            widget: WidgetId(node.0),
            operations: ops.iter().fold(0, |m, op| m | op.mask()),
            path: Vec::new(),
        });
    }

    /// What a stamped copy MEANS — semantic emphasis, never appearance
    /// (docs/styling-plan.md D4). CONST, like [`Self::accepts`]. The root
    /// refuses a role on a kind it does not fit at DECLARE time, naming
    /// both, which is why there is no type-level wall here either.
    pub fn role(&mut self, node: TemplateNodeId, role: crate::Role) {
        self.set(node, Prop::Role, role as i64);
    }

    /// A stamped CONTAINER's own padding, in layout units — the same number
    /// [`Widget::inset`] spells in the live zone (docs/styling-plan.md D3).
    /// Const for [`Self::role`]'s reason; container kinds only, and the root
    /// says so at declare time.
    pub fn inset(&mut self, node: TemplateNodeId, pad: impl Into<Inset>) {
        let pad = pad.into();
        self.set(node, Prop::Inset, pad.vertical);
        if let Some(sides) = pad.horizontal {
            self.set(node, Prop::InsetX, sides);
        }
    }

    /// A stamped node's flex weight within its stamped row or column, the
    /// blueprint twin of [`Tx::grow`].
    pub fn grow(&mut self, node: TemplateNodeId, weight: f64) {
        self.set(node, Prop::Grow, weight);
    }

    fn apply_source(&mut self, node: TemplateNodeId, prop: Prop, src: SourceInner) {
        let value = match src {
            SourceInner::Const(v) => PropValue::Const(v),
            SourceInner::Signal(s) => PropValue::Signal(s),
            SourceInner::Field(field) => PropValue::Element { level: 0, field },
        };
        self.tx.ops.push(TxOp::SetProperty {
            widget: WidgetId(node.0),
            prop,
            value,
        });
    }

    /// Declare a collection inside the template: each stamped copy gets
    /// its own instance, addressed via `at(key)` on the returned root
    /// handle. Return it from the template body so handlers can reach
    /// it — for_each hands the body's result back out.
    pub fn collection<T: KayaSum>(&mut self) -> Collection<T> {
        let id = self.tx.ctx.alloc_collection();
        self.tx.ctx.register_collection(id);
        self.tx.ops.push(TxOp::CreateCollection {
            id,
            variants: T::VARIANTS.iter().map(|s| s.to_vec()).collect(),
        });
        Collection {
            id,
            path: Vec::new(),
            _element: PhantomData,
        }
    }

    /// A nested For; its collection must be declared in this template.
    /// Returns the For's node alongside the body's result.
    pub fn for_each<T: KayaSum, R>(
        &mut self,
        collection: &Collection<T>,
        body: impl FnOnce(&mut Tpl<'_, '_>) -> R,
    ) -> (TemplateNodeId, R) {
        assert_root(collection);
        let id = self.tx.ctx.alloc_node();
        let parent = self.tx.current_parent();
        self.tx.ops.push(TxOp::CreateFor {
            id: id.0,
            collection: collection.id,
        });
        self.tx.ctx.open_fors.borrow_mut().push(collection.id);
        self.tx.parents.push(0);
        let out = body(&mut Tpl { tx: self.tx });
        self.tx.parents.pop();
        self.tx.ctx.open_fors.borrow_mut().pop();
        self.tx.ops.push(TxOp::TemplateEnd);
        if parent != 0 {
            self.tx.ops.push(TxOp::AddChild {
                parent: WidgetId(parent),
                child: WidgetId(id.0),
            });
        }
        (id, out)
    }

    /// The nested flavor of the sum eliminator.
    pub fn for_each_sum<T: KayaSum, C: KayaCases<T>>(
        &mut self,
        collection: &Collection<T>,
        cases: C,
    ) -> (TemplateNodeId, C::Out) {
        self.for_each(collection, |t| cases.declare(t))
    }

    pub fn when<R>(
        &mut self,
        signal: SignalId,
        body: impl FnOnce(&mut Tpl<'_, '_>) -> R,
    ) -> (TemplateNodeId, R) {
        let id = self.tx.ctx.alloc_node();
        let parent = self.tx.current_parent();
        self.tx.ops.push(TxOp::CreateWhen { id: id.0, signal });
        self.tx.parents.push(0);
        let out = body(&mut Tpl { tx: self.tx });
        self.tx.parents.pop();
        self.tx.ops.push(TxOp::TemplateEnd);
        if parent != 0 {
            self.tx.ops.push(TxOp::AddChild {
                parent: WidgetId(parent),
                child: WidgetId(id.0),
            });
        }
        (id, out)
    }

    /// Attach a live-built context catalog to a template node — the
    /// Tpl-zone anchor. Zone rules: menu items are LIVE and shared across
    /// stamped copies, so the catalog is built BEFORE the template with
    /// [`Tx::context_catalog`] and only the attachment is declared here;
    /// the node must belong to this template case (root-checked). An
    /// activation carries the copy's key path, received by the `_node`
    /// handler flavors. The catalog moves in (one catalog, one anchor).
    pub fn context_menu(&mut self, node: TemplateNodeId, catalog: ContextCatalog) {
        let ContextCatalog { roots } = catalog;
        for item in roots {
            self.tx.ops.push(TxOp::ContextAttachNode { node, item });
        }
    }

    /// The floor: attach one context-catalog root to a template node.
    pub fn context_attach(&mut self, node: TemplateNodeId, item: MenuItemId) {
        self.tx.ops.push(TxOp::ContextAttachNode { node, item });
    }

    /// After [`Tpl::context_menu`]: on each stamped copy, `item` reads the
    /// row's own string field (docs/media-player-plan.md M26).
    pub fn context_label(&mut self, node: TemplateNodeId, item: MenuItemId, field: Field<StrKind>) {
        self.tx.ops.push(TxOp::ContextLabelNode { node, item, level: 0, field: field.index });
    }
}

#[cfg(test)]
mod tests {
    use crate::protocol::{Inbox, Transaction};
    use std::sync::mpsc::Receiver;
    use std::sync::{Arc, Mutex};


    // THE RULE TRIANGLE, checked by the compiler rather than documented:
    // Tx cannot cross a thread (the compile_fail doctest on Tx), AppCtx
    // cannot either (it holds Cell/RefCell, so !Sync), and Poster can.
    // Only the third is assertable positively, so it is asserted here.
    #[test]
    fn a_poster_crosses_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Poster>();
    }

    fn posting_ctx() -> (AppCtx, Poster, Receiver<Transaction>) {
        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, occ_tx);
        let poster = ctx.poster();
        (ctx, poster, tx_rx)
    }

    #[test]
    fn scoped_tx_reentry_refuses_before_posts_or_occurrences() {
        for typed in [false, true] {
            let (ctx, poster, tx_rx) = posting_ctx();
            let todos = ctx.apply(|tx| {
                let todos = tx.collection::<Todo>();
                tx.insert(&todos, "kept", Todo { title: "committed".into(), done: false });
                todos
            });
            tx_rx.try_recv().unwrap();
            let ran = Arc::new(Mutex::new(false));
            let observed = Arc::clone(&ran);
            poster.post(move |_| *observed.lock().unwrap() = true);
            ctx.wake.send(Inbox::Occ(Occurrence::Shutdown)).unwrap();
            let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ctx.apply(|tx| {
                    tx.insert(&todos, "lost", Todo { title: "uncommitted".into(), done: false });
                    if typed {
                        let msgs = super::Messages::<()>::new();
                        msgs.next(&ctx);
                    } else {
                        ctx.next();
                    }
                });
            })).expect_err("scoped transaction reentry was accepted");
            let text = failed.downcast_ref::<String>().map(String::as_str)
                .or_else(|| failed.downcast_ref::<&str>().copied()).unwrap();
            assert!(text.contains("cannot enter the occurrence loop with an open transaction"), "{text}");
            assert!(!*ran.lock().unwrap(), "reentry drained posted work before refusing");
            assert!(tx_rx.try_recv().is_err(), "reentry submitted the failed scope");
            assert_eq!(ctx.open_transactions.get(), 0);
            ctx.apply(|tx| assert_eq!(tx.items(&todos).len(), 1));
            tx_rx.try_recv().unwrap();
            assert!(matches!(ctx.next(), Occurrence::Shutdown));
            assert!(*ran.lock().unwrap(), "refusal lost the queued post");
        }
    }

    #[test]
    fn scoped_tx_nested_manual_poll_cannot_reenter() {
        use std::future::{Future, pending};
        let (ctx, _poster, _tx_rx) = posting_ctx();
        ctx.wake.send(Inbox::Occ(Occurrence::Shutdown)).unwrap();
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ctx.apply(|tx| {
                let mut future = std::pin::pin!(async {
                    ctx.next();
                    pending::<()>().await;
                    std::hint::black_box(tx);
                });
                let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
                let _ = future.as_mut().poll(&mut cx);
            });
        }));
        assert!(failed.is_err(), "nested manual poll reentered the occurrence loop");
        assert_eq!(ctx.open_transactions.get(), 0);
        assert!(matches!(ctx.next(), Occurrence::Shutdown));
    }

    #[test]
    fn scoped_tx_depth_tracks_commit_abort_and_unwind() {
        let (ctx, _poster, _tx_rx) = posting_ctx();
        let outer = ctx.begin();
        ctx.apply(|_| assert_eq!(ctx.open_transactions.get(), 2));
        assert_eq!(ctx.open_transactions.get(), 1);
        drop(outer);
        assert_eq!(ctx.open_transactions.get(), 0);
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ctx.apply(|_| panic!("scoped tx unwind"));
        }));
        assert!(failed.is_err());
        assert_eq!(ctx.open_transactions.get(), 0);
        ctx.apply(|_| {});
        assert_eq!(ctx.open_transactions.get(), 0);
    }

    // POST MUST QUEUE, NOT RUN. A closure executed on the caller's thread
    // would touch AppCtx's Cells concurrently with the app thread, which
    // is precisely what !Sync exists to prevent — so the first assertion
    // is the load-bearing one, and it is a fact rather than a race
    // because the posting thread has been joined by then.
    #[test]
    fn post_queues_for_the_app_thread_in_order() {
        let (ctx, poster, _tx_rx) = posting_ctx();
        let order = Arc::new(Mutex::new(String::new()));

        let worker = {
            let poster = poster.clone();
            let order = Arc::clone(&order);
            std::thread::spawn(move || {
                for c in ["1", "2", "3"] {
                    let order = Arc::clone(&order);
                    poster.post(move |_tx| order.lock().unwrap().push_str(c));
                }
            })
        };
        worker.join().unwrap();
        assert_eq!(
            *order.lock().unwrap(),
            "",
            "post ran the closure on the CALLER's thread"
        );

        ctx.drain_posted();
        assert_eq!(*order.lock().unwrap(), "123", "posts run in the order made");
    }

    // A POST FROM INSIDE A TRANSACTION QUEUES FOR AFTER; IT NEVER NESTS.
    // "ac" then "acb" if queued; "abc" is the only thing nesting can
    // produce, and the two are unreachable from each other — the same
    // discriminator the scene uses (docs/background-work-plan.md §5).
    #[test]
    fn post_from_inside_a_transaction_queues_for_after() {
        let (ctx, poster, _tx_rx) = posting_ctx();
        let seq = Arc::new(Mutex::new(String::new()));

        ctx.apply(|_tx| {
            seq.lock().unwrap().push('a');
            let inner = Arc::clone(&seq);
            poster.post(move |_tx| inner.lock().unwrap().push('b'));
            seq.lock().unwrap().push('c');
        });
        assert_eq!(*seq.lock().unwrap(), "ac", "the post nested inside its transaction");

        ctx.drain_posted();
        assert_eq!(*seq.lock().unwrap(), "acb");
    }

    // A CLOSURE THAT POSTS AGAIN LANDS IN THE NEXT BATCH. drain_posted
    // takes the queue and drops the lock before running any of it, so a
    // self-posting closure cannot loop inside one drain and starve the
    // occurrence channel — an app that re-posts would otherwise never see
    // another click.
    #[test]
    fn a_self_post_waits_for_the_next_drain() {
        let (ctx, poster, _tx_rx) = posting_ctx();
        let ran = Arc::new(Mutex::new(0u32));

        fn again(poster: Poster, ran: Arc<Mutex<u32>>) {
            let p = poster.clone();
            poster.post(move |_tx| {
                let mut n = ran.lock().unwrap();
                *n += 1;
                let keep_going = *n < 3;
                drop(n);
                if keep_going {
                    again(p, ran);
                }
            });
        }
        again(poster, Arc::clone(&ran));

        ctx.drain_posted();
        assert_eq!(*ran.lock().unwrap(), 1, "a self-post must wait for the next batch");
        ctx.drain_posted();
        assert_eq!(*ran.lock().unwrap(), 2);
    }

    /// A wake sender for tests that never post. Deliberately NOT a clone
    /// of the test's own occ_tx: a live clone keeps the inbox connected,
    /// and the tests that `drop(occ_tx)` are asserting exactly that
    /// disconnect. Tests that DO post make a real clone themselves.
    fn no_wake() -> mpsc::Sender<Inbox> {
        mpsc::channel().0
    }
    use std::sync::mpsc;

    use super::{AppCtx, KayaRecord, KayaSum, PathKey, Poster, Tx};
    use crate::protocol::{Path, Value, ValueType};
    use kaya_derive::KayaGen;

    #[derive(KayaGen, Clone, Debug, PartialEq)]
    struct Todo {
        title: String,
        done: bool,
    }

    /// One declaration drives all three: the schema, the conversions,
    /// and the field tokens — none can drift from the others.
    #[test]
    fn record_derives_schema_conversions_and_tokens() {
        assert_eq!(Todo::SCHEMA, &[ValueType::Str, ValueType::Bool]);
        let todo = Todo { title: "buy milk".into(), done: false };
        let values = todo.to_values();
        assert_eq!(values, vec![Value::from("buy milk"), Value::Bool(false)]);
        assert_eq!(Todo::from_values(&values), todo);
        assert_eq!(Todo::title().index, 0);
        assert_eq!(Todo::done().index, 1);
    }

    /// A command is one pushed op — pure wire data, no model state —
    /// and an abandoned transaction ships none of them: the ops vector
    /// dies with the Tx, which is the whole rollback story for
    /// commands ("insert + clear" aborting must not clear the field
    /// either, since the two were promised as atomic).
    #[test]
    fn commands_push_ops_and_die_with_an_abandoned_tx() {
        use crate::protocol::{CommandKind, TxOp, WidgetKind};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let field = tx.widget(WidgetKind::Entry);
        tx.clear(field);
        tx.focus(field);
        assert!(matches!(
            tx.ops[tx.ops.len() - 2],
            TxOp::WidgetCommand { command: CommandKind::Clear, .. }
        ));
        assert!(matches!(
            tx.ops[tx.ops.len() - 1],
            TxOp::WidgetCommand { command: CommandKind::Focus, .. }
        ));
        drop(tx); // abandoned: nothing may ship
        assert!(tx_rx.try_recv().is_err(), "an abandoned tx shipped its records");
    }

    /// A context for the asset tests: they send nothing and receive
    /// nothing, they only need a Tx to hang the call off.
    fn asset_ctx() -> AppCtx {
        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        AppCtx::new(occ_rx, tx_tx, no_wake())
    }

    /// `tx.asset(name)` answers the bytes of the file the build shipped,
    /// and the three ways of reading them agree: the borrow, the
    /// `Deref`, and the owned reader.
    #[test]
    fn an_asset_reads_the_file_the_build_shipped() {
        // Resolves a real asset — see crate::assets::serially.
        let _serial = crate::assets::serially();
        use std::io::Read;

        let ctx = asset_ctx();
        let tx = ctx.begin();
        let font = tx.asset("fonts/sora-wght.ttf");

        // The vendored font's byte count, the same fact assets.rs pins,
        // asserted again HERE because a truncated or short read would
        // otherwise reach a scene as a font the platform silently
        // declines to register.
        assert_eq!(font.len(), 111400);
        assert!(!font.is_empty());
        assert_eq!(font.bytes().len(), font.len());
        assert_eq!(&font[..8], &font.bytes()[..8], "Deref and bytes() disagree");

        let mut owned = Vec::new();
        font.reader().read_to_end(&mut owned).expect("an in-memory cursor cannot fail");
        assert_eq!(owned, font.bytes(), "the reader is not the asset's bytes");

        // Debug prints the count and never the font.
        assert_eq!(format!("{font:?}"), "Asset(111400 bytes)");
    }

    /// THE PROPERTY THE ASSET ROUTE EXISTS FOR: an asset handed to a blob
    /// consumer is not copied. The op carries the SAME allocation the core
    /// read into, and a byte spelling necessarily carries a different one.
    /// Asserted on the POINTER rather than the contents, because equal
    /// contents is exactly what a copy would also produce.
    #[test]
    fn an_asset_reaches_a_blob_consumer_without_a_copy() {
        // Resolves a real asset — see crate::assets::serially.
        let _serial = crate::assets::serially();
        use crate::protocol::TxOp;

        let ctx = asset_ctx();
        let mut tx = ctx.begin();
        let font = tx.asset("fonts/sora-wght.ttf");
        let read_into = font.bytes().as_ptr();

        tx.brand_typeface_with("Sora", &[], Some(&font));
        let TxOp::SetBrandTypeface(request) = tx.ops.last().expect("the op queued") else {
            panic!("brand_typeface_with lowered to something that is not a typeface request");
        };
        let blob = request.font.as_ref().expect("the font rode along");
        assert_eq!(blob.0.as_ptr(), read_into, "the asset's bytes were COPIED into the op");
        assert_eq!(blob.0.len(), font.len());

        let owned: Vec<u8> = font.bytes().to_vec();
        let guest_owns = owned.as_ptr();
        tx.brand_typeface_with("Sora", &[], Some(&owned));
        let TxOp::SetBrandTypeface(request) = tx.ops.last().expect("the second op queued") else {
            panic!("brand_typeface_with lowered to something that is not a typeface request");
        };
        let blob = request.font.as_ref().expect("the font rode along");
        assert_ne!(blob.0.as_ptr(), guest_owns, "a guest's own bytes must be copied, not aliased");
        assert_eq!(&blob.0[..], &owned[..], "the copy is not the bytes it was made from");

        // THE IDENTITY CARRIES NOTHING NOW (docs/tasks-s3-plan.md N4):
        // the declaration is an empty record, and the root fills it from
        // the asset root's own identity.toml.
        tx.app_identity();
        let TxOp::SetAppIdentity(identity) = tx.ops.last().expect("the identity op queued") else {
            panic!("app_identity lowered to something that is not an identity");
        };
        assert!(identity.name.is_empty() && identity.icon.is_none());
    }

    /// A MISS PANICS WITH THE CORE'S SENTENCE, byte for byte. The
    /// binding writes no prose of its own: assets.rs is the one author,
    /// so a Rust guest and a Haskell guest are handed the same words and
    /// one scene can freeze them (docs/assets-plan.md, invariant 1).
    #[test]
    fn a_missing_asset_panics_with_the_cores_sentence_verbatim() {
        // Resolves a real asset — see crate::assets::serially.
        let _serial = crate::assets::serially();
        let ctx = asset_ctx();
        let tx = ctx.begin();

        // The default hook would print the panic to stderr and read as
        // a failure in a passing run; it goes back the way it was.
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            tx.asset("fonts/nope.ttf");
        }));
        std::panic::set_hook(previous);

        let payload = caught.expect_err("a missing asset must not return an Asset");
        let message = payload
            .downcast_ref::<String>()
            .expect("a formatted panic carries a String")
            .clone();
        assert_eq!(message, crate::assets::asset_why_not("fonts/nope.ttf"));
        assert!(message.contains("no asset named \"fonts/nope.ttf\""), "{message}");
        assert!(message.contains("fonts/sora-wght.ttf"), "the census is missing: {message}");
    }

    /// The walls are the CORE's, reached through this surface: a name
    /// that climbs out of the root is refused before any filesystem is
    /// touched, and the raise says which rule it broke.
    #[test]
    fn asset_refuses_a_name_that_escapes_the_root() {
        let ctx = asset_ctx();
        let tx = ctx.begin();

        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            tx.asset("../../Cargo.toml");
        }));
        std::panic::set_hook(previous);

        let payload = caught.expect_err("an escaping name must not resolve");
        let message = payload.downcast_ref::<String>().expect("a String payload").clone();
        assert!(message.contains("climbs out of the asset root"), "{message}");
    }

    /// A patch is recorded writes: each setter emits exactly one
    /// update_field op and mutates one model slot — no whole-record
    /// travel, no diff.
    #[test]
    fn patch_records_typed_field_writes() {
        use crate::protocol::TxOp;

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        tx.insert(&todos, "a", Todo { title: "milk".into(), done: false });
        let ops_before = tx.ops.len();

        todos.patch(&mut tx, "a").done(true).title("oat milk");

        let field_writes: Vec<_> = tx.ops[ops_before..]
            .iter()
            .map(|op| match op {
                TxOp::CollectionUpdateField { field, value, .. } => (*field, value.clone()),
                other => panic!("patch lowered to {other:?}, not update_field"),
            })
            .collect();
        assert_eq!(
            field_writes,
            vec![(1, Value::Bool(true)), (0, Value::from("oat milk"))]
        );
        assert_eq!(
            tx.items(&todos),
            vec![(Value::from("a"), Todo { title: "oat milk".into(), done: true })]
        );
    }

    #[derive(crate::KayaGen, Clone, Debug, PartialEq)]
    struct Track {
        art_url: String,
        art: Vec<u8>,
        phase: crate::protocol::ImagePhase,
    }

    /// N7 (docs/network-images-plan.md): the guarded chain is ONE record,
    /// and the binding's own model takes it only while the guard holds.
    #[test]
    fn patch_if_records_one_guarded_write() {
        use crate::protocol::{ImagePhase, TxOp};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let mut tx = ctx.begin();
        let tracks = tx.collection::<Track>();
        tx.insert(&tracks, "t1", Track { art_url: "u/1".into(), art: Vec::new(), phase: ImagePhase::Loading });
        let before = tx.ops.len();
        tracks.patch_if(&mut tx, "t1", Track::art_url(), "u/old".to_owned()).art(vec![1u8, 2]).phase(ImagePhase::Shown);
        tracks.patch_if(&mut tx, "t1", Track::art_url(), "u/1".to_owned()).art(vec![9u8]).phase(ImagePhase::Shown);
        let records: Vec<_> = tx.ops[before..]
            .iter()
            .map(|op| match op {
                TxOp::CollectionPatchIf { guard, changes, .. } => (guard.clone(), changes.len()),
                other => panic!("patch_if lowered to {other:?}"),
            })
            .collect();
        assert_eq!(records, vec![(Value::from("u/old"), 2), (Value::from("u/1"), 2)]);
        assert_eq!(
            tx.get(&tracks, &Value::from("t1")),
            Some(Track { art_url: "u/1".into(), art: vec![9], phase: ImagePhase::Shown }),
            "the model took the moved-on write or missed the holding one"
        );
    }

    #[test]
    fn path_key_extracts_the_typed_field() {
        let path: Path = vec![Value::Str("a".into())];
        assert_eq!(path.key::<String>(0), "a".to_string());
    }

    #[test]
    #[should_panic(expected = "kaya: expected a Str field, model holds I64(3)")]
    fn path_key_on_the_wrong_type_panics_naming_the_level_and_type() {
        let path: Path = vec![Value::I64(3)];
        let _: String = path.key(0);
    }

    #[test]
    fn collection_get_reads_one_row_present_and_absent() {
        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        tx.insert(&todos, "a", Todo { title: "milk".into(), done: false });

        assert_eq!(todos.get(&tx, "a"), Some(Todo { title: "milk".into(), done: false }));
        assert_eq!(todos.get(&tx, "missing"), None);
    }

    /// The request-builder types that only take effect at their terminal
    /// `.show()` carry `#[must_use]`, so a dropped chain is a compiler
    /// warning rather than a silent no-op.
    #[test]
    fn dialog_and_notification_refs_are_must_use() {
        let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/app.rs"))
            .expect("app.rs reads back");
        let lines: Vec<&str> = source.lines().collect();
        let mut found = 0;
        for name in ["FileDialogRef", "SaveDialogRef", "FontDialogRef", "NotificationRef"] {
            let decl = format!("pub struct {name}");
            let idx = lines
                .iter()
                .position(|l| l.contains(&decl))
                .unwrap_or_else(|| panic!("{name} not declared in app.rs"));
            assert!(
                idx > 0 && lines[idx - 1].contains("#[must_use"),
                "{name} is missing #[must_use] on the line above its declaration"
            );
            found += 1;
        }
        println!("dialog_and_notification_refs_are_must_use: {found} refs checked");
        assert_eq!(found, 4);
    }

    /// A move is a keyed reposition: the model reorders (items reads
    /// the new order back) and the wire carries the same keys-only
    /// delta. The sugar verbs (front, after) lower to the same op, and
    /// order-preserving calls are no-ops that ship nothing — mirroring
    /// the scene's own semantics exactly.
    #[test]
    fn move_reorders_model_and_records_keys() {
        use crate::protocol::TxOp;

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        for key in ["a", "b", "c"] {
            tx.insert(&todos, key, Todo { title: key.into(), done: false });
        }
        let keys = |tx: &Tx<'_>| -> Vec<Value> {
            tx.items(&todos).iter().map(|(k, _)| k.clone()).collect()
        };

        tx.move_to_end(&todos, "a");
        assert_eq!(keys(&tx), vec![Value::from("b"), Value::from("c"), Value::from("a")]);
        tx.move_before(&todos, "a", "b");
        assert_eq!(keys(&tx), vec![Value::from("a"), Value::from("b"), Value::from("c")]);
        tx.move_to_front(&todos, "c");
        assert_eq!(keys(&tx), vec![Value::from("c"), Value::from("a"), Value::from("b")]);
        match tx.ops.last() {
            // move_to_front is sugar: the wire carries the same
            // anchored move_before.
            Some(TxOp::CollectionMove { key, before, .. }) => {
                assert_eq!(key, &Value::from("c"));
                assert_eq!(before, &Some(Value::from("a")));
            }
            other => panic!("expected a collection_move, got {other:?}"),
        }
        tx.move_after(&todos, "c", "a");
        assert_eq!(keys(&tx), vec![Value::from("a"), Value::from("c"), Value::from("b")]);
        tx.move_after(&todos, "b", "c");
        assert_eq!(keys(&tx), vec![Value::from("a"), Value::from("c"), Value::from("b")]);
        tx.move_after(&todos, "b", "b");

        // Order-preserving calls are no-ops that emit nothing: the two
        // trailing move_after calls (already directly after, after
        // itself) shipped no records, and neither does moving before
        // itself or fronting the current first.
        let ops = tx.ops.len();
        tx.move_before(&todos, "a", "a");
        tx.move_to_front(&todos, "a");
        assert_eq!(tx.ops.len(), ops);
    }

    #[test]
    #[should_panic(expected = "move of missing key")]
    fn move_of_missing_key_panics() {
        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        tx.insert(&todos, "a", Todo { title: "a".into(), done: false });
        tx.move_to_end(&todos, "missing");
    }

    #[test]
    #[should_panic(expected = "move before missing key")]
    fn move_before_missing_anchor_panics() {
        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        tx.insert(&todos, "a", Todo { title: "a".into(), done: false });
        tx.move_before(&todos, "a", "missing");
    }

    /// A derived signal recomputes from the collection after every
    /// mutation, into the same transaction — and an abandoned Tx
    /// abandons its registration with its records.
    #[test]
    fn derived_signal_recomputes_per_mutation() {
        use crate::protocol::TxOp;

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        let items_left = todos.derive(&mut tx, |items| {
            let n = items.iter().filter(|(_, t)| !t.done).count();
            format!("{n} left")
        });

        let last_write = |tx: &Tx<'_>| match tx.ops.last() {
            Some(TxOp::WriteSignal { id, value }) => (id.0, value.clone()),
            other => panic!("expected a derived write, got {other:?}"),
        };

        tx.insert(&todos, "a", Todo { title: "milk".into(), done: false });
        assert_eq!(last_write(&tx), (items_left.0, Value::from("1 left")));
        todos.patch(&mut tx, "a").done(true);
        assert_eq!(last_write(&tx), (items_left.0, Value::from("0 left")));
        tx.remove(&todos, "a");
        assert_eq!(last_write(&tx), (items_left.0, Value::from("0 left")));
        tx.commit();

        // A second transaction still recomputes (the registration was
        // promoted at commit) ...
        let mut tx = ctx.begin();
        tx.insert(&todos, "b", Todo { title: "eggs".into(), done: false });
        assert_eq!(last_write(&tx), (items_left.0, Value::from("1 left")));
        tx.commit();

        // ... but a derive registered in an abandoned Tx never lands.
        let mut tx = ctx.begin();
        let _dropped = todos.derive(&mut tx, |items| items.len() as i64);
        drop(tx);
        assert_eq!(ctx.derived.borrow()[&todos.id].len(), 1);
    }

    use crate::protocol::{Occurrence, Prop, WidgetId, WidgetKind};
    use crate::scene::Scene;

    /// The Msg tier maps, skips, and ends: a registered widget's
    /// occurrence comes back as the guest's own variant, an unmapped
    /// occurrence folds into nothing, and Shutdown is None.
    #[test]
    fn messages_map_skip_and_end() {
        use super::Messages;
        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _keep) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let add = tx.widget(WidgetKind::Button);
        let other = tx.widget(WidgetKind::Button);
        tx.commit();

        #[derive(Clone, Debug, PartialEq)]
        enum Msg {
            Add,
        }
        let msgs = Messages::new();
        msgs.on_click(add, Msg::Add);

        occ_tx.send(Inbox::Occ(Occurrence::ButtonClicked { id: other })).unwrap();
        occ_tx.send(Inbox::Occ(Occurrence::ButtonClicked { id: add })).unwrap();
        occ_tx.send(Inbox::Occ(Occurrence::Shutdown)).unwrap();
        assert_eq!(msgs.next(&ctx), Some(Msg::Add));
        assert_eq!(msgs.next(&ctx), None);
    }

    /// The row trace's Drop is the close: a break mid-loop still ends
    /// the template and parents the For — RAII, not a guard.
    #[test]
    fn row_trace_closes_on_break() {
        use crate::protocol::TxOp;
        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        let root = tx
            .column(|tx| {
                for mut row in todos.rows(tx) {
                    row.label(Todo::title());
                    break; // the row drops here; Drop closes the template
                }
            })
            .id();
        tx.mount(root);
        tx.commit();

        let ops = tx_rx.try_recv().expect("committed ops");
        let end = ops
            .iter()
            .position(|op| matches!(op, TxOp::TemplateEnd))
            .expect("template closed despite the break");
        // The For's add_child lands after template_end (the cross-zone
        // rule), parenting it into the column.
        assert!(
            ops[end..].iter().any(|op| matches!(
                op,
                TxOp::AddChild { parent, .. } if *parent == root
            )),
            "the For parented into the enclosing container"
        );
    }

    /// A BODY'S VALUE ARRIVES: a container hands back what its closure
    /// returned, so a handle made inside reaches the enclosing scope with
    /// no `Option` slot to smuggle it through (DESIGN.md, Binding
    /// conventions: the chain family's `.value()`/`.into_parts()`).
    #[test]
    fn a_container_body_hands_its_value_back() {
        use crate::protocol::{TxOp, WidgetKind};

        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let button_after = |tx: &Tx<'_>, from: usize| {
            tx.ops[from..]
                .iter()
                .find_map(|op| match op {
                    TxOp::CreateWidget { id, kind: WidgetKind::Button } => Some(*id),
                    _ => None,
                })
                .expect("the body declared a button")
        };

        let mut tx = ctx.begin();
        let at = tx.ops.len();
        let (container, inner) = tx.column(|tx| tx.button("go").id()).into_parts();
        assert_eq!(inner, button_after(&tx, at), "into_parts lost the body's result");
        assert_ne!(container, inner, "the container answered its child's id");

        let at = tx.ops.len();
        let only = tx.row(|tx| tx.button("again").id()).value();
        assert_eq!(only, button_after(&tx, at), "value() is not the body's result");
    }

    /// A BODY SEES ITS CONTAINER: the chain family's closure takes the
    /// transaction, and [`Tx::container`] answers the handle every
    /// declaration inside the body is parenting into — nested bodies each
    /// seeing their own.
    #[test]
    fn a_container_body_sees_its_container() {
        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let (outer, (seen_outer, inner, seen_inner)) = tx
            .column(|tx| {
                let seen_outer = tx.container();
                let (inner, seen_inner) = tx.row(|tx| tx.container()).into_parts();
                (seen_outer, inner, seen_inner)
            })
            .into_parts();
        assert_eq!(seen_outer, outer, "the body saw a container that is not its own");
        assert_eq!(seen_inner, inner, "the nested body saw the enclosing container");
        assert_ne!(outer, inner);
    }

    /// And outside every body it refuses rather than answering 0, which is
    /// no widget.
    #[test]
    #[should_panic(expected = "container() outside any container body")]
    fn container_outside_a_body_refuses() {
        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let tx = ctx.begin();
        let _ = tx.container();
    }

    /// ONE ID SPACE: a template node draws from the widget counter, so an
    /// app hands out ONE number sequence and scene.rs's two "already
    /// exists" walls can never fire on an id kaya minted (DESIGN.md,
    /// Binding conventions). The exact run is the assertion — a private
    /// node counter passes `assert_ne` while restarting at 1.
    #[test]
    fn widgets_and_template_nodes_draw_from_one_counter() {
        use crate::protocol::WidgetKind;

        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let live = tx.widget(WidgetKind::Label).0;
        let todos = tx.collection::<Todo>();
        let mut node = 0;
        let (site, ()) = tx.for_each(&todos, |t| node = t.widget(WidgetKind::Label).0);
        let after = tx.widget(WidgetKind::Label).0;
        assert_ne!(node, live);
        assert_ne!(node, site.0);
        assert_ne!(node, after);
        assert_eq!((live, site.0, node, after), (1, 2, 3, 4));
    }

    /// THE NESTED TRACE AND THE TEMPLATE-ZONE BUTTON ARE SPELLING:
    /// milestone2's shape built at the explicit floor and built in the sugar
    /// emit the same records in the same order, IDS INCLUDED — one
    /// allocation more or fewer on either side renumbers everything after it
    /// while still rendering something plausible.
    #[test]
    fn nested_row_trace_matches_the_floor_records() {
        use crate::protocol::{Prop, WidgetKind};

        fn floor() -> String {
            let (_occ_tx, occ_rx) = mpsc::channel();
            let (tx_tx, tx_rx) = mpsc::channel();
            let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
            let mut tx = ctx.begin();
            let groups = tx.collection::<Todo>();
            let root = tx
                .column(|tx| {
                    tx.for_each(&groups, |t| {
                        t.column(|t| {
                            let name = t.widget(WidgetKind::Label);
                            t.bind_element(name, Prop::Text, 0);
                            let items = t.collection::<Todo>();
                            t.for_each(&items, |t| {
                                t.column(|t| {
                                    let text = t.widget(WidgetKind::Label);
                                    t.bind_element(text, Prop::Text, 0);
                                    let remove = t.widget(WidgetKind::Button);
                                    t.set(remove, Prop::Text, "remove");
                                });
                            });
                        });
                    });
                })
                .id();
            tx.mount(root);
            tx.commit();
            format!("{:#?}", tx_rx.try_recv().expect("committed ops"))
        }

        fn sugar() -> String {
            let (_occ_tx, occ_rx) = mpsc::channel();
            let (tx_tx, tx_rx) = mpsc::channel();
            let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
            let mut tx = ctx.begin();
            let groups = tx.collection::<Todo>();
            let root = tx
                .column(|tx| {
                    for mut group in groups.rows(tx) {
                        group.column(|t| {
                            t.label(Todo::title());
                            let items = t.collection::<Todo>();
                            for mut item in items.rows(t) {
                                item.column(|t| {
                                    t.label(Todo::title());
                                    t.button("remove");
                                });
                            }
                        });
                    }
                })
                .id();
            tx.mount(root);
            tx.commit();
            format!("{:#?}", tx_rx.try_recv().expect("committed ops"))
        }

        assert_eq!(sugar(), floor());
    }

    #[test]
    fn nested_table_rows_map_copy_sorts_through_the_node() {
        use super::{Messages, Sort};
        use crate::protocol::{Occurrence, TemplateNodeId, TxOp};

        #[derive(Clone, Debug, PartialEq)]
        enum Msg {
            Sort(Vec<Value>, u32),
        }

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let msgs = Messages::new();

        let mut table = None;
        let mut tx = ctx.begin();
        let groups = tx.collection::<Todo>();
        let root = tx
            .column(|tx| {
                for mut group in groups.rows(tx) {
                    group.column(|t| {
                        let positions = t.collection::<Todo>();
                        let rows = positions
                            .rows(t)
                            .columns(&["Name", "Done"], Sort::none())
                            .on_sort(&msgs, Msg::Sort);
                        table = Some(rows.id());
                        for mut position in rows {
                            position.row(|t| {
                                t.label(Todo::title());
                                t.checkbox(Todo::done());
                            });
                        }
                    });
                }
            })
            .id();
        tx.mount(root);
        tx.commit();

        let table: TemplateNodeId = table.expect("nested table node");
        let ops = tx_rx.try_recv().expect("committed ops");
        assert!(ops.iter().any(|op| matches!(
            op,
            TxOp::SetColumnHeaders { widget, path, .. }
                if widget.0 == table.0 && path.is_empty()
        )));

        let path = vec![Value::from("brokerage")];
        occ_tx
            .send(Inbox::Occ(Occurrence::InstanceSortRequested {
                node: table,
                path: path.clone(),
                column: 1,
            }))
            .unwrap();
        occ_tx.send(Inbox::Occ(Occurrence::Shutdown)).unwrap();
        assert_eq!(msgs.next(&ctx), Some(Msg::Sort(path, 1)));
    }

    /// THE ROW'S OWN FIELDS: a nested collection declared in the TEMPLATE
    /// zone carries the record schema, and narrowing it to one stamped copy
    /// keeps the element type. Rust holds the second half in the type
    /// system, so what a test adds is that the KEY is threaded through and
    /// the schema is the record's.
    #[test]
    fn a_nested_record_collection_carries_its_schema_and_addresses_the_copy() {
        use crate::protocol::TxOp;

        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let accounts = tx.collection::<String>();
        let (_list, positions) = tx.for_each(&accounts, |t| t.collection::<Todo>());
        tx.insert(&accounts, "brokerage", "Brokerage".to_owned());

        let copy = positions.at("brokerage");
        tx.insert(&copy, "aapl", Todo { title: "AAPL".into(), done: false });
        assert_eq!(
            tx.items(&copy),
            vec![("aapl".into(), Todo { title: "AAPL".into(), done: false })],
            "the copy's model must hold records — `at` is what carries T \
             across the key path"
        );
        assert_eq!(
            tx.len(&positions),
            0,
            "the write was addressed to a copy and must not reach the \
             collection's own table"
        );

        tx.commit();
        let ops = tx_rx.try_recv().expect("committed ops");
        assert!(
            ops.iter().any(|op| matches!(
                op,
                TxOp::CreateCollection { variants, .. }
                    if variants.as_slice() == [Todo::SCHEMA.to_vec()]
            )),
            "the nested collection must be born with the RECORD schema; the \
             scalar one compiles and leaves every row one string wide"
        );
        assert!(
            ops.iter().any(|op| matches!(
                op,
                TxOp::CollectionInsert { path, key, .. }
                    if path.as_slice() == [Value::from("brokerage")]
                        && *key == Value::from("aapl")
            )),
            "the record insert must carry the copy's key path; a narrowing \
             that drops it writes the parent's table in silence"
        );
    }

    #[test]
    fn columns_at_emits_the_copy_path_before_the_titles() {
        use super::Sort;
        use crate::protocol::{TemplateNodeId, TxOp};

        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let path = vec![Value::from("brokerage"), Value::I64(7)];
        let table = TemplateNodeId(41);

        let mut tx = ctx.begin();
        tx.columns_at(table, &path, &["Name", "Done"], Sort::desc(1));
        tx.commit();

        assert!(matches!(
            tx_rx.try_recv().expect("committed ops").as_slice(),
            [TxOp::SetColumnHeaders { widget, sorted, direction, path: got, titles }]
                if widget.0 == table.0
                    && *sorted == 1
                    && *direction == crate::wire::SORT_DESC
                    && got == &path
                    && titles == &["Name".to_owned(), "Done".to_owned()]
        ));
    }

    /// The round trip minus any backend: the app builds the milestone-1
    /// scene, an occurrence reaches it, and the answering write resolves
    /// through the scene into the label's property set.
    #[test]
    fn occurrence_to_resolved_set_round_trip() {
        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let app = std::thread::spawn(move || {
            let mut tx = ctx.begin();
            let text = tx.signal("Clicked 0 times");
            let column = tx.widget(WidgetKind::Column);
            let button = tx.widget(WidgetKind::Button);
            tx.set(button, Prop::Text, "Click me");
            let label = tx.widget(WidgetKind::Label);
            tx.bind(label, Prop::Text, text);
            tx.add_child(column, button);
            tx.add_child(column, label);
            tx.mount(column);
            tx.commit();

            let mut count = 0u64;
            loop {
                match ctx.next() {
                    Occurrence::ButtonClicked { .. } => {
                        count += 1;
                        let mut tx = ctx.begin();
                        tx.write(text, format!("Clicked {count} times"));
                        tx.commit();
                    }
                    Occurrence::InstanceButtonClicked { .. } => {}
                    Occurrence::Activated { .. } | Occurrence::InstanceActivated { .. } => {}
                    Occurrence::SelectionChanged { .. } | Occurrence::InstanceSelectionChanged { .. } => {}
                    Occurrence::TextChanged { .. }
                    | Occurrence::InstanceTextChanged { .. }
                    | Occurrence::Submitted { .. }
                    | Occurrence::InstanceSubmitted { .. }
                    | Occurrence::TextEdited { .. }
                    | Occurrence::InstanceTextEdited { .. }
                    | Occurrence::TextFormatted { .. }
                    | Occurrence::InstanceTextFormatted { .. }
                    | Occurrence::TextSelected { .. }
                    | Occurrence::InstanceTextSelected { .. }
                    | Occurrence::Toggled { .. }
                    | Occurrence::InstanceToggled { .. }
                    | Occurrence::CloseRequested { .. }
                    | Occurrence::WindowClosed { .. }
                    | Occurrence::AlertResult { .. }
                    | Occurrence::NotificationResult { .. }
                    | Occurrence::ToastResult { .. }
                    | Occurrence::FileDialogResult { .. }
                    | Occurrence::EntryPopped { .. }
                    | Occurrence::BackRequested { .. }
                    | Occurrence::SheetDismissed { .. }
                    | Occurrence::DismissRequested { .. }
                    | Occurrence::SectionSelected { .. }
                    | Occurrence::DocumentSelected { .. }
                    | Occurrence::DocumentCloseRequested { .. }
                    | Occurrence::DocumentsCloseRequested { .. }
                    | Occurrence::DocumentClosed { .. }
                    | Occurrence::NewDocumentRequested { .. }
                    | Occurrence::DocumentMoved { .. }
                    | Occurrence::DocumentsDetached { .. }
                    | Occurrence::FullscreenChanged { .. }
                    | Occurrence::ValueChanged { .. }
                    | Occurrence::InstanceValueChanged { .. }
                    | Occurrence::ValueCommitted { .. }
                    | Occurrence::InstanceValueCommitted { .. }
                    | Occurrence::DateChanged { .. }
                    | Occurrence::InstanceDateChanged { .. }
                    | Occurrence::TimeChanged { .. }
                    | Occurrence::InstanceTimeChanged { .. }
                    | Occurrence::ColorChanged { .. }
                    | Occurrence::InstanceColorChanged { .. }
                    | Occurrence::RangeChanged { .. }
                    | Occurrence::InstanceRangeChanged { .. }
                    | Occurrence::RangeCommitted { .. }
                    | Occurrence::InstanceRangeCommitted { .. }
                    | Occurrence::MenuActivated { .. }
                    | Occurrence::InstanceMenuActivated { .. }
                    | Occurrence::MenuToggled { .. }
                    | Occurrence::InstanceMenuToggled { .. }
                    | Occurrence::MenuValueChanged { .. }
                    | Occurrence::InstanceMenuValueChanged { .. }
                    | Occurrence::ClipboardResult { .. }
                    | Occurrence::Pasted { .. }
                    | Occurrence::InstancePasted { .. }
                    | Occurrence::Dropped { .. }
                    | Occurrence::InstanceDropped { .. }
                    | Occurrence::DragEnded { .. }
                    | Occurrence::InstanceDragEnded { .. }
                    | Occurrence::Undone { .. }
                    | Occurrence::Redone { .. }
                    | Occurrence::SortRequested { .. }
                    | Occurrence::InstanceSortRequested { .. }
                    | Occurrence::DrawRequested { .. }
                    | Occurrence::InstanceDrawRequested { .. }
                    | Occurrence::Tick { .. }
                    | Occurrence::InstanceTick { .. }
                    | Occurrence::PlayerChanged { .. }
                    | Occurrence::PlayerPosition { .. }
                    | Occurrence::SeekCompleted { .. }
                    | Occurrence::PlayerTracks { .. }
                    | Occurrence::CaptionCue { .. }
                    | Occurrence::VideoVisibility { .. }
                    | Occurrence::InstanceVideoVisibility { .. }
                    | Occurrence::ImageNeeded { .. }
                    | Occurrence::ImageReleased { .. }
                    | Occurrence::SessionAction { .. }
                    | Occurrence::ReaderFrame { .. }
                    | Occurrence::ReaderProgress { .. }
                    | Occurrence::ReaderPeaks { .. }
                    | Occurrence::ReaderDone { .. }
                    | Occurrence::ImageLoaded { .. }
                    | Occurrence::CaptureChanged { .. }
                    | Occurrence::CapturePermission { .. }
                    | Occurrence::CaptureDevices { .. }
                    | Occurrence::CaptureOverrun { .. }
                    | Occurrence::VoiceChanged { .. } => {}
                    Occurrence::FontFamilies { .. } => {}
                    Occurrence::FontFaces { .. } | Occurrence::FontDialogResult { .. } => {}
                    Occurrence::LinkOpened { .. } | Occurrence::BackupLeft { .. } => {}
                    Occurrence::Shutdown => break,
                }
            }
        });

        // Play the core's role: apply the construction, click twice,
        // apply the writes, and check the label's resolved text.
        let mut scene = Scene::new();
        let construction = tx_rx.recv().unwrap();
        let ops = scene.apply(construction);
        assert!(ops.len() >= 8);

        occ_tx.send(Inbox::Occ(Occurrence::ButtonClicked { id: WidgetId(2) })).unwrap();
        occ_tx.send(Inbox::Occ(Occurrence::ButtonClicked { id: WidgetId(2) })).unwrap();

        let _ = scene.apply(tx_rx.recv().unwrap());
        let last = scene.apply(tx_rx.recv().unwrap());
        match &last[..] {
            [crate::protocol::ApplyOp::SetProp { value, .. }] => {
                assert_eq!(*value, crate::protocol::Value::from("Clicked 2 times"));
            }
            other => panic!("unexpected ops: {other:?}"),
        }

        drop(occ_tx);
        app.join().unwrap();
    }

    /// The patch-producing contract: reads are the fold of the patches
    /// (this transaction's included), a removed parent entry purges
    /// descendant instances, and a dropped (uncommitted) transaction
    /// rolls its model edits back. Template-declared handles escape as
    /// the template body's return value.
    #[test]
    fn collection_model_folds_purges_and_rolls_back() {
        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let groups = tx.collection::<String>();
        let (_list, items) = tx.for_each(&groups, |t| t.collection::<String>());

        let g1_items = items.at("g1");
        tx.insert(&groups, "g1", "Work");
        tx.insert(&g1_items, "a", "send report");
        tx.insert(&g1_items, "b", "buy milk");
        assert_eq!(tx.len(&groups), 1);
        assert_eq!(tx.len(&g1_items), 2);
        tx.update(&g1_items, "a", "file report");
        assert_eq!(tx.items(&g1_items)[0], ("a".into(), "file report".into()));

        // Removing the group tears down its copy; the items instance
        // inside it purges along the declared-parent edge.
        tx.remove(&groups, "g1");
        assert_eq!(tx.len(&groups), 0);
        assert_eq!(tx.len(&g1_items), 0);
        tx.commit();
        let _ = tx_rx.recv().unwrap();

        // An abandoned transaction abandons its model edits too.
        {
            let mut tx = ctx.begin();
            tx.insert(&groups, "g2", "Home");
            assert_eq!(tx.len(&groups), 1);
        }
        assert_eq!(ctx.begin().len(&groups), 0);
    }

    /// The minter, on its own terms: one counter per INSTANCE starting
    /// at 0, mint = counter+1 — and an abandoned transaction does NOT
    /// hand the key back. A key that two commits could both be given is
    /// not an identity, so the counter is deliberately outside the
    /// rollback journal (which puts the model back, and only that).
    #[test]
    fn fresh_keys_are_minted_per_instance_and_never_rewind() {
        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let groups = tx.collection::<String>();
        let (_list, items) = tx.for_each(&groups, |t| t.collection::<String>());
        let (g1, g2) = (items.at("g1"), items.at("g2"));

        assert_eq!(tx.insert_fresh(&groups, "Work"), 1);
        assert_eq!(tx.insert_fresh(&groups, "Home"), 2);
        // A SEPARATE TABLE IS A SEPARATE SEQUENCE: keys are unique
        // within an instance, so that is what a counter is per.
        assert_eq!(tx.insert_fresh(&g1, "send report"), 1);
        assert_eq!(tx.insert_fresh(&g1, "buy milk"), 2);
        assert_eq!(tx.insert_fresh(&g2, "water the plants"), 1);
        assert_eq!(
            tx.items(&g1),
            vec![
                (Value::I64(1), "send report".to_string()),
                (Value::I64(2), "buy milk".to_string()),
            ],
            "the minted key is what the entry is filed under"
        );
        tx.commit();

        // An abandoned transaction takes its records with it — and
        // leaves the counter where it is.
        {
            let mut tx = ctx.begin();
            assert_eq!(tx.insert_fresh(&groups, "Errands"), 3);
        }
        let mut tx = ctx.begin();
        assert_eq!(tx.len(&groups), 2, "the abandoned insert is gone");
        assert_eq!(
            tx.insert_fresh(&groups, "Errands"),
            4,
            "a spent key is spent: the minter never hands 3 out again"
        );
    }

    /// Absorption: an explicit I64 key at or above the counter carries
    /// it up, so hand-chosen and minted keys share one space in either
    /// order and a mint can never collide. A key of any other type
    /// cannot collide with an I64 at all and moves nothing.
    #[test]
    fn an_explicit_i64_key_carries_the_minter_past_it() {
        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let todos = tx.collection::<String>();
        tx.insert(&todos, 7i64, "imported");
        assert_eq!(tx.insert_fresh(&todos, "typed"), 8, "past the explicit key");
        // At the counter, not above it: 8 is taken, so the next mint is
        // still the one after it.
        tx.insert(&todos, 8i64, "reimported");
        assert_eq!(tx.insert_fresh(&todos, "typed again"), 9);
        // Below the counter: nothing to clear.
        tx.insert(&todos, 2i64, "older");
        assert_eq!(tx.insert_fresh(&todos, "and again"), 10);
        // A Str key shares no space with an I64.
        tx.insert(&todos, "t99", "named");
        assert_eq!(tx.insert_fresh(&todos, "last"), 11);
    }

    /// THE RULE THE HAND-SPELLED COUNTERS RESTED ON, now the binding's.
    /// A history walk replays captured keys inside the core and never
    /// re-enters this insert path, so an undo cannot rewind the counter
    /// and the next mint is still fresh — the duplicate-key panic nine
    /// guests were one undo/redo/add interleave away from.
    #[test]
    fn a_mint_after_an_undo_and_a_redo_is_still_fresh() {
        use crate::protocol::{DEFAULT_WINDOW, Occurrence, UndoDelta, UndoEntry, UndoOrder};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        let milk = tx.insert_fresh(&todos, Todo { title: "milk".into(), done: false });
        assert_eq!(milk, 1);
        tx.commit();

        // The core's inverse for that add, then its forward again: the
        // same key both ways, authored where the entry was captured.
        let step = |state: Option<(u32, Vec<Value>)>, order: Vec<Value>| UndoDelta {
            entries: vec![UndoEntry {
                collection: todos.id,
                path: vec![],
                key: Value::I64(milk),
                state,
            }],
            orders: if order.is_empty() {
                vec![]
            } else {
                vec![UndoOrder { collection: todos.id, path: vec![], keys: order }]
            },
            ..UndoDelta::default()
        };
        occ_tx
            .send(Inbox::Occ(Occurrence::Undone {
                window: DEFAULT_WINDOW,
                label: "add milk".into(),
                delta: step(None, vec![]),
            }))
            .unwrap();
        assert!(matches!(ctx.next(), Occurrence::Undone { .. }));

        // THE INTERLEAVE, which is the whole danger: the table is empty
        // again, so a counter that reads the model (its length, or its
        // highest key — both hand-spellings this replaces) mints 1 a
        // second time and the redo below lands on top of it.
        let mut tx = ctx.begin();
        assert_eq!(tx.len(&todos), 0, "the undo took the entry out");
        assert_eq!(
            tx.insert_fresh(&todos, Todo { title: "tea".into(), done: false }),
            2,
            "the undo moved no counter"
        );
        tx.commit();

        occ_tx
            .send(Inbox::Occ(Occurrence::Redone {
                window: DEFAULT_WINDOW,
                label: "add milk".into(),
                delta: step(
                    Some((0, vec![Value::from("milk"), Value::Bool(false)])),
                    vec![Value::I64(1), Value::I64(2)],
                ),
            }))
            .unwrap();
        assert!(matches!(ctx.next(), Occurrence::Redone { .. }));

        let mut tx = ctx.begin();
        assert_eq!(
            tx.items(&todos),
            vec![
                (Value::I64(1), Todo { title: "milk".into(), done: false }),
                (Value::I64(2), Todo { title: "tea".into(), done: false }),
            ],
            "two adds, two entries, two names — the redo overwrote nothing"
        );
        assert_eq!(
            tx.insert_fresh(&todos, Todo { title: "buns".into(), done: false }),
            3,
            "and the walk left the sequence where it was"
        );
    }

    /// The root-handle guard: a For binds the collection, never an
    /// `at(...)` instance.
    #[test]
    #[should_panic(expected = "not an instance")]
    fn for_each_rejects_instance_handles() {
        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let mut tx = ctx.begin();
        let c = tx.collection::<String>();
        let _ = tx.for_each(&c.at("g1"), |_| ());
    }

    /// EVERY TEMPLATE CONSTRUCTOR'S ELEMENT-SOURCE ARM IS REACHABLE — not
    /// merely declared: Python shipped `progress(value=<element field>)` for
    /// months with the accessors misspelled, so every "does it exist" check
    /// passed and calling it raised AttributeError (docs/sugar-pass-plan.md
    /// D3). Each value-bearing constructor is handed a FIELD of the row's
    /// element and must emit `PropValue::Element` naming it.
    #[test]
    fn every_template_source_arm_binds_the_row_s_own_field() {
        use crate::protocol::{PropValue, TxOp};
        use super::{BoolKind, F64Kind, Field, StrKind};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let mut tx = ctx.begin();

        let rows = tx.collection::<String>();
        let text: Field<StrKind> = Field::new(0);
        let num: Field<F64Kind> = Field::new(0);
        // One node per source-taking constructor, each fed the row's
        // own field. `label`, `checkbox` and `button` are the three that
        // predate this pass and ride along, so the sweep is every
        // value-bearing constructor in the zone rather than the new ones.
        let (_list, nodes) = tx.for_each(&rows, |t| {
            // The PROP setters join the sweep the same way
            // (docs/tpl-props-plan.md P1): each is handed the row's own
            // field and must emit the Element binding. A setter that took
            // the argument and dropped it is exactly Python's D3.
            let e = t.entry();
            t.a11y_id(e, text);
            t.a11y_label(e, text);
            let b = t.button(text);
            t.a11y_hint(b, text);
            vec![
                ("label", t.label(text), Prop::Text),
                ("checkbox", t.checkbox(Field::<BoolKind>::new(0)), Prop::Checked),
                ("button", b, Prop::Text),
                ("entry_bound", t.entry_bound(text), Prop::Text),
                ("textarea_bound", t.textarea_bound(text), Prop::Text),
                ("progress", t.progress(num), Prop::Value),
                ("slider", t.slider(0.0, 1.0, num), Prop::Value),
                ("select", t.select(&["a", "b"], num), Prop::Value),
                ("radio", t.radio(&["a", "b"], num), Prop::Value),
                ("segmented", t.segmented(&["a", "b"], num), Prop::Value),
                ("a11y_id", e, Prop::A11yId),
                ("a11y_label", e, Prop::A11yLabel),
                ("a11y_hint", b, Prop::A11yHint),
            ]
        });

        for (what, node, want) in &nodes {
            // Matched per (node, PROP), not per node: two sourced props
            // on one node would otherwise vouch for each other, and a
            // setter that dropped its argument would hide behind its
            // sibling's Element bind.
            let bound = tx.ops.iter().any(|op| {
                matches!(
                    op,
                    TxOp::SetProperty {
                        widget,
                        prop,
                        value: PropValue::Element { level: 0, field: 0 },
                    } if widget.0 == node.0 && prop == want
                )
            });
            assert!(
                bound,
                "kaya: the template `{what}` constructor accepted a field of the \
                 row's element and emitted no Element binding for it — the source \
                 arm is declared but not reachable, which is exactly the shape \
                 that shipped in Python for months and passed every check that \
                 only asked whether the constructor exists"
            );
        }

        // ANTI-VACUITY: a loop over an empty list asserts nothing, and a
        // template body that returned early would leave one.
        assert_eq!(
            nodes.len(),
            13,
            "kaya: the source-arm sweep walked {} constructors, not the 13 the \
             zone has — a constructor added without a row here is one this test \
             cannot speak for",
            nodes.len()
        );
    }

    // --- Menus ----------------------------------------------------------

    /// The bar chain's emission shape, record by record: create, label,
    /// bar-append (the anchor), then each child's create + label +
    /// append + chained props — and the chain's shortcut goes out
    /// CANONICALIZED (case and modifier order), the binding's one
    /// parser at work.
    #[test]
    fn menu_chains_emit_the_wire_shapes() {
        use crate::protocol::{DEFAULT_WINDOW, MenuItemKind, MenuProp, PropValue, TxOp};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let can_save = tx.signal(false);
        let start = tx.ops.len();
        let (file, save) = tx
            .window(DEFAULT_WINDOW)
            .menu("File", |m| {
                m.item("Save").shortcut("Shift+PRIMARY+s").enabled(can_save).id()
            })
            .into_parts();

        let ops = &tx.ops[start..];
        assert_eq!(ops.len(), 8, "got {ops:?}");
        assert!(matches!(ops[0],
            TxOp::MenuItemCreate { item, kind: MenuItemKind::Menu } if item == file));
        assert!(matches!(&ops[1],
            TxOp::SetMenuProp { item, prop: MenuProp::Label, value: PropValue::Const(Value::Str(s)) }
                if *item == file && s == "File"));
        assert!(matches!(ops[2],
            TxOp::MenubarAppend { window: DEFAULT_WINDOW, item } if item == file));
        assert!(matches!(ops[3],
            TxOp::MenuItemCreate { item, kind: MenuItemKind::Action } if item == save));
        assert!(matches!(&ops[4],
            TxOp::SetMenuProp { item, prop: MenuProp::Label, value: PropValue::Const(Value::Str(s)) }
                if *item == save && s == "Save"));
        assert!(matches!(ops[5],
            TxOp::MenuItemAppend { parent, child } if parent == file && child == save));
        assert!(matches!(&ops[6],
            TxOp::SetMenuProp { item, prop: MenuProp::Shortcut, value: PropValue::Const(Value::Str(s)) }
                if *item == save && s == "primary+shift+s"));
        assert!(matches!(&ops[7],
            TxOp::SetMenuProp { item, prop: MenuProp::Enabled, value: PropValue::Signal(sig) }
                if *item == save && *sig == can_save));
    }

    /// The two stateful contracts: a toggle's `checked` binds a signal
    /// (the Checkbox contract), and a radio group emits its options in
    /// declaration order with `value` chained AFTER the body — a const
    /// integral index.
    #[test]
    fn toggle_and_radio_group_chains_emit_their_contracts() {
        use crate::protocol::{DEFAULT_WINDOW, MenuItemKind, MenuProp, PropValue, TxOp};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let details_on = tx.signal(false);
        let start = tx.ops.len();
        let details = tx
            .window(DEFAULT_WINDOW)
            .menu("View", |m| m.toggle("Details").checked(details_on).id())
            .out;
        let ops = &tx.ops[start..];
        assert_eq!(ops.len(), 7, "got {ops:?}");
        assert!(matches!(ops[3],
            TxOp::MenuItemCreate { item, kind: MenuItemKind::Toggle } if item == details));
        assert!(matches!(&ops[6],
            TxOp::SetMenuProp { item, prop: MenuProp::Checked, value: PropValue::Signal(sig) }
                if *item == details && *sig == details_on));

        let start = tx.ops.len();
        let sort = tx
            .window(DEFAULT_WINDOW)
            .radio_group("Sort", |o| {
                o.option("Name");
                o.option("Date");
            })
            .selected(1)
            .id();
        let ops = &tx.ops[start..];
        assert_eq!(ops.len(), 10, "got {ops:?}");
        assert!(matches!(ops[0],
            TxOp::MenuItemCreate { item, kind: MenuItemKind::RadioGroup } if item == sort));
        assert!(matches!(ops[2],
            TxOp::MenubarAppend { window: DEFAULT_WINDOW, item } if item == sort));
        assert!(matches!(ops[3], TxOp::MenuItemCreate { kind: MenuItemKind::RadioOption, .. }));
        assert!(matches!(ops[5],
            TxOp::MenuItemAppend { parent, .. } if parent == sort));
        assert!(matches!(ops[6], TxOp::MenuItemCreate { kind: MenuItemKind::RadioOption, .. }));
        assert!(matches!(&ops[9],
            TxOp::SetMenuProp { item, prop: MenuProp::Value, value: PropValue::Const(Value::F64(x)) }
                if *item == sort && *x == 1.0));
    }

    /// A live-widget context menu: each body root is created and
    /// attached eagerly (the anchor decides the spelling, never the
    /// kinds), and a separator carries no label record.
    #[test]
    fn context_menu_attaches_roots_to_a_live_widget() {
        use crate::protocol::{MenuItemKind, TxOp};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let status = tx.signal("ready");
        let target = tx.label(status).id();
        let start = tx.ops.len();
        let rename = tx.context_menu(target, |m| {
            let rename = m.item("Rename").id();
            m.separator();
            rename
        });
        let ops = &tx.ops[start..];
        assert_eq!(ops.len(), 5, "got {ops:?}");
        assert!(matches!(ops[0],
            TxOp::MenuItemCreate { item, kind: MenuItemKind::Action } if item == rename));
        assert!(matches!(ops[2],
            TxOp::ContextAttach { widget, item } if widget == target && item == rename));
        assert!(matches!(ops[3], TxOp::MenuItemCreate { kind: MenuItemKind::Separator, .. }));
        assert!(matches!(ops[4],
            TxOp::ContextAttach { widget, .. } if widget == target));
    }

    /// The Tpl-zone split the protocol forces: the catalog's items are
    /// LIVE — created before the template opens — and only the
    /// attachment record sits between CreateFor and TemplateEnd.
    #[test]
    fn node_context_catalogs_build_live_and_attach_in_template() {
        use crate::protocol::TxOp;

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let (catalog, remove) = tx.context_catalog(|m| m.item("Remove").id());
        let groups = tx.collection::<String>();
        let (_list, ()) = tx.for_each(&groups, |t| {
            let name = t.label("g");
            t.context_menu(name, catalog);
        });

        let at = |pred: &dyn Fn(&TxOp) -> bool| tx.ops.iter().position(|op| pred(op)).unwrap();
        let create_at = at(&|op| matches!(op, TxOp::MenuItemCreate { .. }));
        let for_at = at(&|op| matches!(op, TxOp::CreateFor { .. }));
        let attach_at =
            at(&|op| matches!(op, TxOp::ContextAttachNode { item, .. } if *item == remove));
        let end_at = at(&|op| matches!(op, TxOp::TemplateEnd));
        assert!(
            create_at < for_at && for_at < attach_at && attach_at < end_at,
            "items live, attach templated: {create_at} < {for_at} < {attach_at} < {end_at}"
        );
    }

    /// The append-at-any-time reopening chain: rename the retained
    /// grouping item, append a child with its own chained props, and
    /// mutate a sibling's prop — each one record, in call order.
    #[test]
    fn reopening_retained_items_chains_props_and_appends() {
        use crate::protocol::{DEFAULT_WINDOW, MenuItemKind, MenuProp, PropValue, TxOp};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let (file, save) = tx
            .window(DEFAULT_WINDOW)
            .menu("File", |m| m.item("Save").id())
            .into_parts();
        let start = tx.ops.len();
        let publish = tx
            .menu(file)
            .label("Document")
            .append(|m| m.item("Publish").primary(true).id());
        tx.menu(save).primary(false);

        let ops = &tx.ops[start..];
        assert_eq!(ops.len(), 6, "got {ops:?}");
        assert!(matches!(&ops[0],
            TxOp::SetMenuProp { item, prop: MenuProp::Label, value: PropValue::Const(Value::Str(s)) }
                if *item == file && s == "Document"));
        assert!(matches!(ops[1],
            TxOp::MenuItemCreate { item, kind: MenuItemKind::Action } if item == publish));
        assert!(matches!(ops[3],
            TxOp::MenuItemAppend { parent, child } if parent == file && child == publish));
        assert!(matches!(&ops[4],
            TxOp::SetMenuProp { item, prop: MenuProp::Primary, value: PropValue::Const(Value::Bool(true)) }
                if *item == publish));
        assert!(matches!(&ops[5],
            TxOp::SetMenuProp { item, prop: MenuProp::Primary, value: PropValue::Const(Value::Bool(false)) }
                if *item == save));
    }

    /// The whole sugar surface against the real root: the scene accepts
    /// the canonical catalog, a stamp attaches the shared node catalog
    /// carrying the copy's key path (the noun), and a later transaction
    /// reopens the catalog live.
    #[test]
    fn menu_construction_round_trips_the_root() {
        use crate::protocol::{ApplyOp, DEFAULT_WINDOW};

        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let can_save = tx.signal(false);
        let details_on = tx.signal(false);
        let status = tx.signal("ready");
        let groups = tx.collection::<String>();
        let (root, (target, remove)) = tx
            .column(|tx| {
                let target = tx.label(status).id();
                let (catalog, remove) = tx.context_catalog(|m| m.item("Remove").id());
                let _ = tx.for_each(&groups, |t| {
                    let name = t.label("g");
                    t.context_menu(name, catalog);
                });
                (target, remove)
            })
            .into_parts();
        tx.mount(root);
        let (file, save) = tx
            .window(DEFAULT_WINDOW)
            .menu("File", |m| {
                m.item("Save").shortcut("Primary+S").enabled(can_save).id()
            })
            .into_parts();
        let _details = tx
            .window(DEFAULT_WINDOW)
            .menu("View", |m| m.toggle("Details").checked(details_on).id())
            .out;
        let _sort = tx
            .window(DEFAULT_WINDOW)
            .radio_group("Sort", |o| {
                o.option("Name");
                o.option("Date");
            })
            .selected(0)
            .id();
        let _rename = tx.context_menu(target, |m| m.item("Rename").id());
        tx.commit();

        let mut scene = Scene::new();
        let applied = scene.apply(tx_rx.recv().unwrap());
        assert_eq!(
            applied
                .iter()
                .filter(|op| matches!(op, ApplyOp::MenubarAppend { .. }))
                .count(),
            3
        );
        assert_eq!(
            applied
                .iter()
                .filter(|op| matches!(op, ApplyOp::ContextAttach { .. }))
                .count(),
            1
        );

        // Stamping an entry attaches the SHARED catalog to the copy,
        // carrying the copy's key path.
        let mut tx = ctx.begin();
        tx.insert(&groups, "g2", "Home");
        tx.commit();
        let applied = scene.apply(tx_rx.recv().unwrap());
        let (item, path) = applied
            .iter()
            .find_map(|op| match op {
                ApplyOp::ContextAttachNode { item, path, .. } => Some((*item, path.clone())),
                _ => None,
            })
            .expect("the stamp attached the shared catalog");
        assert_eq!(item, remove);
        assert_eq!(path, vec![Value::from("g2")]);

        // Reopen live: rename File, append Publish, add a fourth
        // top-level menu, demote Save — the root re-validates each
        // against the retained anchors.
        let mut tx = ctx.begin();
        let publish = tx
            .menu(file)
            .label("Document")
            .append(|m| m.item("Publish").primary(true).id());
        let _tools = tx
            .window(DEFAULT_WINDOW)
            .menu("Tools", |m| m.item("Inspect").id())
            .id();
        tx.menu(save).primary(false);
        tx.commit();
        let applied = scene.apply(tx_rx.recv().unwrap());
        assert!(applied.iter().any(
            |op| matches!(op, ApplyOp::MenuItemAppend { child, .. } if *child == publish)
        ));
        assert_eq!(
            applied
                .iter()
                .filter(|op| matches!(op, ApplyOp::MenubarAppend { .. }))
                .count(),
            1
        );
    }

    /// The Msg tier over menus: one table keyed by item id, all three
    /// contracts, and the node flavors carrying the copy's key path.
    /// Unmapped items fold into nothing.
    #[test]
    fn menu_messages_map_the_three_contracts_and_node_flavors() {
        use super::Messages;
        use crate::protocol::{MenuItemId, Occurrence, Path};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _keep) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let save = MenuItemId(1);
        let details = MenuItemId(2);
        let sort = MenuItemId(3);
        let remove = MenuItemId(4);
        let unmapped = MenuItemId(9);

        #[derive(Clone, Debug, PartialEq)]
        enum Msg {
            Save,
            Details(bool),
            Sorted(usize),
            Removed(Path),
        }
        let msgs = Messages::new();
        msgs.on_menu_item(save, Msg::Save);
        msgs.on_menu_toggle(details, Msg::Details);
        msgs.on_menu_select(sort, Msg::Sorted);
        msgs.on_menu_item_node(remove, Msg::Removed);

        let keys: Path = vec![Value::from("g2"), Value::from("a")];
        occ_tx.send(Inbox::Occ(Occurrence::MenuActivated { item: unmapped })).unwrap();
        occ_tx.send(Inbox::Occ(Occurrence::MenuActivated { item: save })).unwrap();
        occ_tx
            .send(Inbox::Occ(Occurrence::MenuToggled { item: details, checked: true }))
            .unwrap();
        occ_tx
            .send(Inbox::Occ(Occurrence::MenuValueChanged { group: sort, index: 1.0 }))
            .unwrap();
        occ_tx
            .send(Inbox::Occ(Occurrence::InstanceMenuActivated { item: remove, path: keys.clone() }))
            .unwrap();
        occ_tx.send(Inbox::Occ(Occurrence::Shutdown)).unwrap();

        assert_eq!(msgs.next(&ctx), Some(Msg::Save));
        assert_eq!(msgs.next(&ctx), Some(Msg::Details(true)));
        assert_eq!(msgs.next(&ctx), Some(Msg::Sorted(1)));
        assert_eq!(msgs.next(&ctx), Some(Msg::Removed(keys)));
        assert_eq!(msgs.next(&ctx), None);
    }

    /// The binding's one shortcut parser: ASCII case variants and any
    /// modifier order canonicalize to lowercase primary, shift, alt,
    /// key. Policy (key floor, shift rules, escape, the reserved
    /// union) is the root's — not re-judged here.
    #[test]
    fn shortcut_spellings_canonicalize() {
        for (raw, canonical) in [
            ("primary+s", "primary+s"),
            ("PRIMARY+S", "primary+s"),
            ("Shift+Primary+s", "primary+shift+s"),
            ("alt+SHIFT+primary+F5", "primary+shift+alt+f5"),
            ("Alt+Enter", "alt+enter"),
            ("delete", "delete"),
        ] {
            assert_eq!(super::normalize_shortcut(raw), canonical, "spelling {raw:?}");
        }
    }

    #[test]
    #[should_panic(expected = "contains whitespace")]
    fn shortcut_whitespace_is_rejected() {
        super::normalize_shortcut("primary + s");
    }

    #[test]
    #[should_panic(expected = "platform alias")]
    fn shortcut_aliases_are_rejected() {
        super::normalize_shortcut("Ctrl+S");
    }

    #[test]
    #[should_panic(expected = "repeats modifier")]
    fn shortcut_repeated_modifiers_are_rejected() {
        super::normalize_shortcut("primary+primary+s");
    }

    #[test]
    #[should_panic(expected = "has no key")]
    fn shortcut_without_a_key_is_rejected() {
        super::normalize_shortcut("primary+shift");
    }

    #[test]
    #[should_panic(expected = "empty token")]
    fn shortcut_with_an_empty_token_is_rejected() {
        super::normalize_shortcut("primary+");
    }

    #[test]
    #[should_panic(expected = "unknown modifier")]
    fn shortcut_with_two_keys_is_rejected() {
        super::normalize_shortcut("primary+s+t");
    }

    // --- Undo (docs/undo-plan.md D2, D5) --------------------------------

    /// The marker rides at the head however late it is named. A handler
    /// naturally builds first and knows what the step WAS afterwards, so
    /// the wire's head-of-batch rule must not turn ordinary code into a
    /// footgun.
    #[test]
    fn undoable_puts_the_marker_at_the_head_whenever_it_is_called() {
        use crate::protocol::TxOp;

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        tx.insert(&todos, "a", Todo { title: "milk".into(), done: false });
        tx.undoable("add todo");
        match &tx.ops[0] {
            TxOp::UndoGroup { window, label } => {
                assert_eq!(*window, crate::protocol::DEFAULT_WINDOW);
                assert_eq!(label, "add todo");
            }
            other => panic!("the marker is not at the head: {other:?}"),
        }
        assert_eq!(
            tx.ops
                .iter()
                .filter(|op| matches!(op, TxOp::UndoGroup { .. }))
                .count(),
            1
        );
    }

    #[test]
    #[should_panic(expected = "already an undo group")]
    fn a_transaction_takes_one_name() {
        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        drop(occ_tx);
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let mut tx = ctx.begin();
        tx.undoable("first");
        tx.undoable("second");
    }

    /// THE MIRROR FOLLOWS THE CORE, and it follows it at `AppCtx::next`
    /// — the one place the raw loop and Messages both take occurrences
    /// from. An undo moved core state without a transaction, so a mirror
    /// that did not reconcile would answer every read-back with state
    /// docs/rich-text-plan.md R1: the binding's fold must match the core's.
    #[test]
    fn delivered_edits_fold_into_the_binding_s_document() {
        use crate::protocol::{Occurrence, TextRange, TextRun, WidgetId};

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let field = WidgetId(1);

        let send = |occ| occ_tx.send(crate::protocol::Inbox::Occ(occ)).unwrap();
        send(Occurrence::TextEdited {
            id: field,
            range: TextRange::new(0, 0),
            inserted: "Hello world".into(),
            runs: vec![],
            source: 0,
        });
        ctx.next();
        assert_eq!(ctx.document(field).text, "Hello world");
        // Bold "world", then type at its end: the run inherits and rejoins.
        send(Occurrence::TextFormatted {
            id: field,
            range: TextRange::new(6, 11),
            name: "bold".into(),
            value: Some("true".into()),
        });
        ctx.next();
        send(Occurrence::TextEdited {
            id: field,
            range: TextRange::new(11, 11),
            inserted: " again".into(),
            runs: vec![TextRun::new(0, 6, "bold", "true")],
            source: 0,
        });
        ctx.next();
        let doc = ctx.document(field);
        assert_eq!(doc.text, "Hello world again");
        assert_eq!(doc.runs, vec![TextRun::new(6, 17, "bold", "true")]);
        assert_eq!(doc.attr_at(6, "bold"), Some("true"));
        assert_eq!(doc.attr_at(0, "bold"), None);
        send(Occurrence::TextFormatted {
            id: field,
            range: TextRange::new(6, 8),
            name: "bold".into(),
            value: None,
        });
        ctx.next();
        assert_eq!(ctx.document(field).runs, vec![TextRun::new(8, 17, "bold", "true")]);
        send(Occurrence::TextEdited {
            id: field,
            range: TextRange::new(5, 9),
            inserted: String::new(),
            runs: vec![],
            source: 0,
        });
        ctx.next();
        let doc = ctx.document(field);
        assert_eq!(doc.text, "Hellold again");
        assert_eq!(doc.runs, vec![TextRun::new(5, 13, "bold", "true")]);
        drop(occ_tx);
    }

    /// A written document reads back without a round trip.
    #[test]
    fn a_written_document_reads_back_at_once() {
        let (_occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let doc = super::Document::new("Hello world")
            .bold(6..11)
            .link(0..5, "https://kaya.dev");
        let mut tx = ctx.begin();
        let field = crate::protocol::WidgetId(1);
        tx.set_document(field, &doc);
        tx.commit();
        assert_eq!(ctx.document(field), doc);
    }

    #[test]
    fn an_undone_delta_reconciles_the_model_mirror() {
        use crate::protocol::{
            Occurrence, UndoDelta, UndoEntry, UndoOrder, DEFAULT_WINDOW,
        };

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());

        let mut tx = ctx.begin();
        let todos = tx.collection::<Todo>();
        for key in ["a", "b"] {
            tx.insert(&todos, key, Todo { title: key.into(), done: false });
        }
        tx.commit();

        // What the core would send after undoing "add c, retitle a,
        // drop b, reorder": every run at once.
        let delta = UndoDelta {
            signals: vec![],
            texts: vec![],
            entries: vec![
                UndoEntry {
                    collection: todos.id,
                    path: vec![],
                    key: Value::from("c"),
                    state: None,
                },
                UndoEntry {
                    collection: todos.id,
                    path: vec![],
                    key: Value::from("a"),
                    state: Some((0, vec![Value::from("Alpha"), Value::Bool(true)])),
                },
            ],
            orders: vec![UndoOrder {
                collection: todos.id,
                path: vec![],
                keys: vec![Value::from("b"), Value::from("a")],
            }],
        };
        occ_tx
            .send(Inbox::Occ(Occurrence::Undone {
                window: DEFAULT_WINDOW,
                label: "shuffle".into(),
                delta,
            }))
            .unwrap();
        // The RAW loop, deliberately: the floor is the documented
        // fallback, so it cannot be the tier that misses this.
        let occ = ctx.next();
        assert!(matches!(occ, Occurrence::Undone { .. }));

        let tx = ctx.begin();
        assert_eq!(
            tx.items(&todos),
            vec![
                (Value::from("b"), Todo { title: "b".into(), done: false }),
                (Value::from("a"), Todo { title: "Alpha".into(), done: true }),
            ],
            "the payload's order and states, not the mirror's memory of them"
        );
    }

    /// Per window and PERSISTENT — the section handler's stance, not the
    /// alert's: a history is walked as often as the user likes.
    #[test]
    fn on_undone_and_on_redone_stay_registered() {
        use crate::protocol::{Occurrence, UndoDelta, DEFAULT_WINDOW};

        #[derive(Debug, PartialEq)]
        enum Msg {
            Undid(String),
            Redid(String),
        }

        let (occ_tx, occ_rx) = mpsc::channel();
        let (tx_tx, _tx_rx) = mpsc::channel();
        let ctx = AppCtx::new(occ_rx, tx_tx, no_wake());
        let msgs = super::Messages::<Msg>::new();
        msgs.on_undone(DEFAULT_WINDOW, |label, _| Msg::Undid(label));
        msgs.on_redone(DEFAULT_WINDOW, |label, _| Msg::Redid(label));

        let undone = |window| {
            Inbox::Occ(Occurrence::Undone {
                window,
                label: "add todo".into(),
                delta: UndoDelta::default(),
            })
        };
        // EVERYTHING QUEUED, THEN THE CHANNEL CLOSED, and only then read.
        // `next` blocks until something maps, so a version of this test
        // that sent one at a time would HANG rather than fail if the
        // registration turned out to be one-shot — and a negative test that
        // hangs is not a test.
        for occ in [
            undone(DEFAULT_WINDOW),
            undone(DEFAULT_WINDOW),
            Inbox::Occ(Occurrence::Redone {
                window: DEFAULT_WINDOW,
                label: "add todo".into(),
                delta: UndoDelta::default(),
            }),
            // Another window's history is not this one's.
            undone(crate::protocol::WindowId(2)),
        ] {
            occ_tx.send(occ).unwrap();
        }
        drop(occ_tx);
        assert_eq!(msgs.next(&ctx), Some(Msg::Undid("add todo".into())));
        assert_eq!(
            msgs.next(&ctx),
            Some(Msg::Undid("add todo".into())),
            "the registration outlives its first step"
        );
        assert_eq!(msgs.next(&ctx), Some(Msg::Redid("add todo".into())));
        assert_eq!(msgs.next(&ctx), None, "unmapped folds into nothing");
    }

    // THE CORRECTION SLICE (the idiom review, 2026-09-17).

    // R1: a path level that is not there is named by kaya, not by Rust's
    // own "index out of bounds", and try_key is the door the two guests
    // that used to pre-check `is_empty()` now take.
    #[test]
    fn a_path_level_that_is_not_there_is_named() {
        let path: Vec<Value> = vec![Value::Str("a".into())];
        assert_eq!(path.key::<String>(0), "a");
        assert_eq!(path.try_key::<String>(1), None);
        let said = std::panic::catch_unwind(|| path.key::<String>(1)).unwrap_err();
        let said = said
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_else(|| said.downcast_ref::<&str>().map_or(String::new(), |s| (*s).to_string()));
        assert!(
            said.contains("kaya:") && said.contains("1 level(s)") && said.contains("level 1"),
            "the refusal did not name the path and the level: {said}"
        );
    }

    // X2: a flag attribute is a BOOL on both sides, the wire's own string
    // only at the boundary, and a run carries a RANGE.
    #[test]
    fn a_flag_attribute_is_a_bool_on_both_sides() {
        let doc = super::Document::new("abcd")
            .mark(0..2, "italic", true)
            .link(2..4, "https://kaya.dev");
        assert_eq!(doc.runs.len(), 2);
        assert!(doc.runs[0].is_flag(), "a bool mark did not read back as a flag");
        assert_eq!(doc.runs[0].value, "true", "a bool mark did not reach the wire's spelling");
        assert!(!doc.runs[1].is_flag(), "a valued attribute read back as a flag");
        assert_eq!(doc.runs[0].range, 0..2, "a run does not carry its own range");
        assert_eq!(
            super::Document::new("abcd").mark(0..2, "italic", false).runs[0].value,
            "false"
        );
    }

    // X2/S3: a span the wire carried with its ends out of order is refused
    // NAMING THE RECORD — Range's own invariant is unchecked, so a reversed
    // one would read as empty everywhere instead of as the disagreement it
    // is. No scene reaches it.
    #[test]
    fn a_reversed_span_is_refused_naming_the_record() {
        let said = std::panic::catch_unwind(|| crate::wire::decoded_span("a run", 5, 3))
            .unwrap_err();
        let said = said
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_else(|| said.downcast_ref::<&str>().map_or(String::new(), |s| (*s).to_string()));
        assert!(
            said.contains("a run carries 5..3, a reversed span"),
            "the refusal did not name the record and both ends: {said}"
        );
    }
}
