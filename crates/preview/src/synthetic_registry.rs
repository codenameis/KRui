//! IR-driven `SyntheticRegistry` backing standalone `.krui` and isolated `<component>` preview mounts
//! without a compiled Rust backend `#[state_holder]` or `#[component]`.

use crate::synthetic_scan::{collect_doc_requirements, SyntheticListSchema};
pub use crate::synthetic_scan::{
    compile_studio_krui_source, compile_studio_krui_with_context, list_declared_components,
    SyntheticFieldKind,
};
use krui_compiler::CompiledDocument;
use krui_core::registry::{ActionMeta, FieldMeta, FieldRole};
use krui_core::{
    CallError, CanvasDraw, DynCommand, DynInputHandler, DynSignal, LongPressHandler, PinchHandler,
    PointerHandler, Registry, RegistryRef, ScopeRegistry, SwipeHandler, Value, WheelHandler,
};
use krui_signals::{FastPathTransform, Signal};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;

const DEFAULT_SAMPLE_LIST_LEN: usize = 2;
const MAX_ACTION_LOG_ENTRIES: usize = 512;

fn push_bounded_log(log: &Rc<RefCell<VecDeque<String>>>, entry: String) {
    let mut guard = log.borrow_mut();
    if guard.len() >= MAX_ACTION_LOG_ENTRIES {
        let _ = guard.pop_front();
    }
    guard.push_back(entry);
}

struct SyntheticState {
    signals: BTreeMap<String, Signal<Value>>,
    values: BTreeMap<String, Value>,
    field_kinds: BTreeMap<String, SyntheticFieldKind>,
    actions: BTreeSet<String>,
    text_calls: BTreeSet<String>,
    list_schemas: HashMap<String, SyntheticListSchema>,
    next_item_seq: usize,
    action_log: Rc<RefCell<VecDeque<String>>>,
}

/// Pure-KRui reactive `Registry` automatically synthesized from a compiled `.krui` document IR.
///
/// Preserves existing edited signal values across hot-reloads via [`Self::sync_with_document`].
pub struct SyntheticRegistry {
    inner: RefCell<SyntheticState>,
}

impl SyntheticRegistry {
    /// Creates an empty [`SyntheticRegistry`].
    #[must_use]
    pub fn empty() -> Self {
        Self {
            inner: RefCell::new(SyntheticState {
                signals: BTreeMap::new(),
                values: BTreeMap::new(),
                field_kinds: BTreeMap::new(),
                actions: BTreeSet::new(),
                text_calls: BTreeSet::new(),
                list_schemas: HashMap::new(),
                next_item_seq: DEFAULT_SAMPLE_LIST_LEN + 1,
                action_log: Rc::new(RefCell::new(VecDeque::new())),
            }),
        }
    }

    /// Synthesizes a populated [`SyntheticRegistry`] by inspecting all bindings inside `doc`.
    #[must_use]
    pub fn from_document(doc: &CompiledDocument) -> Self {
        let reg = Self::empty();
        reg.sync_with_document(doc);
        reg
    }

    /// Synchronizes new template bindings, lists, and actions from `doc` without overwriting
    /// existing user-modified reactive signal values.
    pub fn sync_with_document(&self, doc: &CompiledDocument) {
        let collected = collect_doc_requirements(&doc.roots);
        let mut st = self.inner.borrow_mut();
        for (path, kind) in collected.fields {
            st.field_kinds.entry(path.clone()).or_insert(kind);
            if is_signal_backed(kind) && !st.signals.contains_key(&path) {
                let val = default_value_for_kind(&path, kind);
                st.signals.insert(path, Signal::new(val));
            } else if !is_signal_backed(kind) && !st.values.contains_key(&path) {
                let log = st.action_log.clone();
                let val = default_handler_value(&path, kind, log);
                st.values.insert(path.clone(), val);
                if kind == SyntheticFieldKind::Command {
                    st.actions.insert(path);
                }
            }
        }
        for (list_path, schema) in collected.lists {
            st.field_kinds
                .entry(list_path.clone())
                .or_insert(SyntheticFieldKind::List);
            if !st.signals.contains_key(&list_path) {
                let sample = build_sample_list(&schema, DEFAULT_SAMPLE_LIST_LEN);
                st.signals.insert(list_path.clone(), Signal::new(sample));
            }
            st.list_schemas.insert(list_path, schema);
        }
        st.actions.extend(collected.actions);
        st.text_calls.extend(collected.text_calls);
    }

    /// Appends one synthesized sample element to the list signal at `path`, returning the new length.
    pub fn push_list_item(&self, path: &str) -> Result<usize, String> {
        let trimmed = path.trim();
        let mut st = self.inner.borrow_mut();
        let Some(&sig) = st.signals.get(trimmed) else {
            return Err(format!("Unknown list signal `{trimmed}`"));
        };
        let seq = st.next_item_seq;
        st.next_item_seq += 1;
        let schema = st.list_schemas.get(trimmed).cloned();
        let next_item = schema.as_ref().map_or_else(
            || Value::Str(format!("item #{seq}")),
            |s| build_sample_item(s, seq),
        );
        drop(st);
        let mut new_len = 0_usize;
        sig.update(|cur| {
            let mut items = match cur {
                Value::List(v) => std::mem::take(v),
                _ => Vec::new(),
            };
            items.push(next_item);
            new_len = items.len();
            *cur = Value::List(items);
        });
        Ok(new_len)
    }

    /// Pops the last item from the list signal at `path`, returning the remaining length.
    pub fn pop_list_item(&self, path: &str) -> Result<usize, String> {
        let trimmed = path.trim();
        let st = self.inner.borrow();
        let Some(&sig) = st.signals.get(trimmed) else {
            return Err(format!("Unknown list signal `{trimmed}`"));
        };
        drop(st);
        let mut new_len = 0_usize;
        sig.update(|cur| {
            if let Value::List(items) = cur {
                let _ = items.pop();
                new_len = items.len();
            }
        });
        Ok(new_len)
    }

    /// Returns a snapshot of action/event invocations triggered via Studio or canvas clicks.
    #[must_use]
    pub fn action_log(&self) -> Vec<String> {
        self.inner
            .borrow()
            .action_log
            .borrow()
            .iter()
            .cloned()
            .collect()
    }

    /// Clears recorded action log entries.
    pub fn clear_action_log(&self) {
        self.inner.borrow().action_log.borrow_mut().clear();
    }
}

impl Registry for SyntheticRegistry {
    fn get(&self, path: &str) -> Option<Value> {
        let trimmed = path.trim();
        let st = self.inner.borrow();
        if let Some(sig) = st.signals.get(trimmed) {
            return Some(sig.get());
        }
        st.values.get(trimmed).cloned()
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        self.inner
            .borrow()
            .signals
            .get(path.trim())
            .copied()
            .map(DynSignal::from_signal)
    }

    fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        let trimmed = name.trim();
        let st = self.inner.borrow();
        let entry = format_call_entry(trimmed, args);
        if let Some(Value::Command(cmd)) = st.values.get(trimmed) {
            let cmd = cmd.clone();
            drop(st);
            cmd.execute();
            return Ok(Value::Unit);
        }
        if st.actions.contains(trimmed) {
            push_bounded_log(&st.action_log, entry);
            return Ok(Value::Unit);
        }
        if st.text_calls.contains(trimmed) {
            return Ok(Value::Str(entry));
        }
        Err(CallError::UnknownMethod(trimmed.to_string()))
    }

    fn validate_call(&self, name: &str, _args: &[Value]) -> Result<Value, CallError> {
        let trimmed = name.trim();
        let st = self.inner.borrow();
        if st.actions.contains(trimmed) || matches!(st.values.get(trimmed), Some(Value::Command(_)))
        {
            Ok(Value::Unit)
        } else if st.text_calls.contains(trimmed) {
            Ok(Value::Str(trimmed.to_string()))
        } else {
            Err(CallError::UnknownMethod(trimmed.to_string()))
        }
    }

    fn list_fields(&self) -> Vec<FieldMeta> {
        let st = self.inner.borrow();
        st.signals
            .iter()
            .map(|(name, sig)| {
                let val = sig.get();
                FieldMeta {
                    name: name.clone(),
                    role: FieldRole::Signal,
                    value_kind: krui_core::registry::infer_value_kind(&val),
                    writable: true,
                }
            })
            .collect()
    }

    fn set_field_value(&self, path: &str, value: Value) -> Result<(), CallError> {
        let trimmed = path.trim();
        let sig = self
            .inner
            .borrow()
            .signals
            .get(trimmed)
            .copied()
            .ok_or_else(|| CallError::UnknownMethod(trimmed.to_string()))?;
        sig.set(value);
        Ok(())
    }

    fn list_actions(&self) -> Vec<ActionMeta> {
        self.inner
            .borrow()
            .actions
            .iter()
            .map(|name| ActionMeta {
                name: name.clone(),
                arg_count: 0,
            })
            .collect()
    }
}

const fn is_signal_backed(kind: SyntheticFieldKind) -> bool {
    !matches!(
        kind,
        SyntheticFieldKind::Command
            | SyntheticFieldKind::InputHandler
            | SyntheticFieldKind::PointerHandler
            | SyntheticFieldKind::WheelHandler
            | SyntheticFieldKind::SwipeHandler
            | SyntheticFieldKind::PinchHandler
            | SyntheticFieldKind::LongPressHandler
            | SyntheticFieldKind::CanvasDraw
            | SyntheticFieldKind::FastTransform
            | SyntheticFieldKind::TextCall
    )
}

fn format_call_entry(name: &str, args: &[Value]) -> String {
    if args.is_empty() {
        return name.to_string();
    }
    let joined = args
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{name}({joined})")
}

fn default_value_for_kind(path: &str, kind: SyntheticFieldKind) -> Value {
    match kind {
        SyntheticFieldKind::Bool => Value::Bool(true),
        SyntheticFieldKind::Int => Value::Int(1),
        SyntheticFieldKind::Float => Value::Float(0.0),
        SyntheticFieldKind::ScaleFloat => Value::Float(1.0),
        SyntheticFieldKind::SizeFloat => Value::Float(120.0),
        SyntheticFieldKind::List => Value::List(Vec::new()),
        SyntheticFieldKind::String => Value::Str(prettify_label(path)),
        _ => Value::Unit,
    }
}

fn default_handler_value(
    path: &str,
    kind: SyntheticFieldKind,
    log: Rc<RefCell<VecDeque<String>>>,
) -> Value {
    let name = path.to_string();
    match kind {
        SyntheticFieldKind::Command => Value::Command(DynCommand::new(
            Rc::new(move || push_bounded_log(&log, name.clone())),
            None,
        )),
        SyntheticFieldKind::InputHandler => {
            Value::InputHandler(DynInputHandler(Rc::new(move |text| {
                push_bounded_log(&log, format!("{name}({text})"));
            })))
        }
        SyntheticFieldKind::PointerHandler => Value::PointerHandler(PointerHandler::new(|_| {})),
        SyntheticFieldKind::WheelHandler => Value::WheelHandler(WheelHandler::new(|_| false)),
        SyntheticFieldKind::SwipeHandler => Value::SwipeHandler(SwipeHandler::new(|_| false)),
        SyntheticFieldKind::PinchHandler => Value::PinchHandler(PinchHandler::new(|_| false)),
        SyntheticFieldKind::LongPressHandler => {
            Value::LongPressHandler(LongPressHandler::new(|_| false))
        }
        SyntheticFieldKind::CanvasDraw => Value::CanvasDraw(CanvasDraw::new(|_, _| {})),
        SyntheticFieldKind::FastTransform => Value::FastTransform(FastPathTransform::default()),
        _ => Value::Str(name),
    }
}

fn prettify_label(path: &str) -> String {
    let leaf = path.rsplit('.').next().unwrap_or(path);
    if leaf.is_empty() {
        "Sample".to_string()
    } else {
        leaf.replace('_', " ")
    }
}

fn build_sample_list(schema: &SyntheticListSchema, count: usize) -> Value {
    Value::List(
        (1..=count)
            .map(|idx| build_sample_item(schema, idx))
            .collect(),
    )
}

fn build_sample_item(schema: &SyntheticListSchema, seq: usize) -> Value {
    if schema.scalar_key {
        return Value::Str(format!("{} #{seq}", schema.item_var));
    }
    let mut rec = ScopeRegistry::new();
    for (field, &kind) in &schema.fields {
        let val = if field == "id" {
            Value::Str(seq.to_string())
        } else {
            match kind {
                SyntheticFieldKind::Bool => Value::Bool(true),
                SyntheticFieldKind::Int => Value::Int(seq as i64),
                SyntheticFieldKind::Float
                | SyntheticFieldKind::ScaleFloat
                | SyntheticFieldKind::SizeFloat => Value::Float(1.0),
                _ => Value::Str(format!("{field} {seq}")),
            }
        };
        rec.insert_signal(field, DynSignal::from_signal(Signal::new(val)));
    }
    let reg_ref: RegistryRef = Rc::new(rec);
    Value::Record(reg_ref)
}
