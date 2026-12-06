//! Tree-walking interpreter (minimal executable closure for Aine).
//!
//! Lets the aine run command actually execute Aine programs. Scope (honest):
//! - full core semantics: fn/let/if/else/for/while/return/break/continue/
//!   match (incl. enum variant patterns), arithmetic/comparison/logic,
//!   strings + f-string interpolation, arrays, structs, Maps, user enums,
//!   impl methods, modules, closures with map/sum, Option/Result with ?
//!   propagation, defer, try/catch;
//! - STUBS (runnable, not real): UI components render nothing, db methods
//!   are no-ops/empty, go{}/ui{} run synchronously.

use std::collections::HashMap;

use crate::ast::{self, Expr, Item, Stmt};

/// FNV-1a hasher: fast for long string keys (char cache lookups).
#[derive(Default)]
#[allow(dead_code)]
struct FnvHasher(u64);
impl std::hash::Hasher for FnvHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 { 0xcbf2_9ce4_8422_2325 } else { self.0 };
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = h;
    }
}

/// 注解槽位的可静态检查族(与 D16 coerce_dyn/__ck_* 的检查范围一致)
enum Fam {
    I,
    F,
    B,
    S,
    Map,
    /// 元素注解(无泛型 = 裸 Vec, 元素动态只查容器形)
    Vec(Option<Box<ast::Type>>),
}

/// A runtime value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(std::sync::Arc<str>),
    Unit,
    Vec(std::sync::Arc<Vec<Value>>),
    Tuple(Vec<Value>),
    Struct { ty: String, fields: Vec<(String, Value)> },
    /// ordered Map<String, V>
    Map(Vec<(String, Value)>),
    /// the Map type itself (for Map.new())
    MapType,
    /// user enum variant: Number(5), Binary(l, r)
    Variant { ty: String, name: String, payload: Vec<Value> },
    Option { some: bool, value: Box<Value> },
    Result { ok: bool, value: Box<Value> },
    Closure {
        params: Vec<String>,
        body: Box<Expr>,
        captured: Vec<HashMap<String, Value>>,
    },
    Range { start: i64, end: i64 },
    /// UI component stub result
    Nil,
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Int(_) => "i32",
            Value::Float(_) => "f64",
            Value::Bool(_) => "bool",
            Value::Str(_) => "String",
            Value::Unit => "()",
            Value::Vec(_) => "Vec",
            Value::Tuple(_) => "tuple",
            Value::Struct { .. } => "struct",
            Value::Map(_) | Value::MapType => "Map",
            Value::Variant { .. } => "enum-variant",
            Value::Option { some, .. } => {
                if *some {
                    "Some"
                } else {
                    "None"
                }
            }
            _ => "value",
        }
    }

    pub fn display(&self) -> String {
        match self {
            Value::Int(i) => i.to_string(),
            Value::Float(f) => {
                let s = format!("{}", f);
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    s
                } else {
                    format!("{}.0", s)
                }
            }
            Value::Bool(b) => b.to_string(),
            Value::Str(s) => s.to_string(),
            Value::Unit => "()".to_string(),
            Value::Vec(items) => {
                let inner: Vec<String> = items.iter().map(|v| v.display()).collect();
                format!("[{}]", inner.join(", "))
            }
            Value::Tuple(items) => {
                let inner: Vec<String> = items.iter().map(|v| v.display()).collect();
                format!("({})", inner.join(", "))
            }
            Value::Struct { ty, fields } => {
                let inner: Vec<String> = fields.iter().map(|(n, v)| format!("{}: {}", n, v.display())).collect();
                format!("{} {{ {} }}", ty, inner.join(", "))
            }
            Value::Map(entries) => {
                let inner: Vec<String> = entries
                    .iter()
                    .map(|(k, v)| format!("{}: {}", k, v.display()))
                    .collect();
                format!("{{ {} }}", inner.join(", "))
            }
            Value::MapType => "<Map>".to_string(),
            Value::Variant { name, payload, .. } => {
                if payload.is_empty() {
                    name.clone()
                } else {
                    let inner: Vec<String> = payload.iter().map(|v| v.display()).collect();
                    format!("{}({})", name, inner.join(", "))
                }
            }
            Value::Option { some, value } => {
                if *some {
                    format!("Some({})", value.display())
                } else {
                    "None".to_string()
                }
            }
            Value::Result { ok, value } => {
                if *ok {
                    format!("Ok({})", value.display())
                } else {
                    format!("Err({})", value.display())
                }
            }
            Value::Closure { .. } => "<closure>".to_string(),
            Value::Range { start, end } => format!("{}..{}", start, end),
            Value::Nil => "<nil>".to_string(),
        }
    }
}

/// How a statement execution ended.
#[derive(Debug, Clone)]
pub enum ControlFlow {
    Ok,
    Return(Value),
    Break,
    Continue,
}

/// Runtime abort: either a hard error or a ?-propagated error value.
#[derive(Debug, Clone)]
pub enum RtError {
    /// hard error: aborts the whole program
    Msg(String),
    /// a Err value propagated by ? — becomes the current function's Result
    Propagate(Value),
    /// a return statement executed inside an expression block; the
    /// enclosing function must return this value
    Return(Value),
    /// `exit(code)` — 以给定退出码终止进程(宿主 rc=code, D16 同)
    Exit(i64),
}

impl RtError {
    pub fn msg(s: impl Into<String>) -> RtError {
        RtError::Msg(s.into())
    }
}

/// The interpreter.
pub struct Interp {
    /// recursion depth guard (debug)
    eval_depth: usize,
    /// call recursion depth guard (debug)
    call_depth: usize,
    /// exec recursion depth guard (debug)
    exec_depth: usize,
    /// user function definitions by name
    fns: HashMap<String, std::rc::Rc<ast::FnDef>>,
    /// #[test] function names in source order (test framework)
    test_fns: Vec<String>,
    /// struct definitions by name
    structs: HashMap<String, Vec<(String, Option<ast::Type>)>>,
    /// enum variant name -> (enum type name, payload arity)
    variants: HashMap<String, (String, usize)>,
    /// 变体名 -> 载荷类型(SD-13)
    variant_payloads: HashMap<String, Vec<ast::Type>>,
    /// enum definitions by name
    enums: HashMap<String, Vec<String>>,
    /// impl methods by struct name (self bound as first param)
    impls: HashMap<String, Vec<std::rc::Rc<ast::FnDef>>>,
    /// global variables (@global)
    globals: HashMap<String, Value>,
    /// ui component names (values in run_ui(...))
    components: std::collections::HashSet<String>,
    /// db 连接路径(init 设定; 缺省 account.db)
    db_cur_path: String,
    /// ui component definitions (UI 运行时渲染)
    ui_defs: std::collections::HashMap<String, ast::UiDef>,
    /// SD-16 无头 UI 模型: 句柄计数(解释执行恒无头; 编译产物=真窗口)
    ui_handles: i64,
    /// SD-16 无头 UI 模型: 控件文本槽(句柄 -> 文本)
    ui_texts: std::collections::HashMap<i64, String>,
    /// SD-16 无头 UI 模型: 列表控件状态(句柄 -> (项, 选中))
    ui_lists: std::collections::HashMap<i64, (Vec<String>, i32)>,
    /// output sink (captured by tests)
    pub output: String,
    /// read_line 注入缓冲(测试/服务用): 优先消费, 空则读真实 stdin
    pub input_lines: std::collections::VecDeque<String>,
    current_fn: String,
    fn_stack: Vec<String>,
    /// string char cache keyed by Arc address; the stored Arc keeps the
    /// allocation alive so a recycled address can never hit stale chars
    char_cache: std::cell::RefCell<std::collections::HashMap<usize, (std::sync::Arc<str>, std::sync::Arc<Vec<char>>)>>,
    /// 调试断点（行号）与命中记录（行号 + 变量快照摘要）
    pub breakpoints: std::collections::HashSet<usize>,
    pub bp_hits: Vec<(usize, String)>,
    /// token 行号表（byte offset → (line, col)）
    locs: Vec<(usize, u32, u32)>,
}

/// Environment: a stack of variable frames.
#[derive(Clone, Debug)]
pub struct Env {
    frames: Vec<HashMap<String, Value>>,
}

impl Env {
    pub fn new() -> Env {
        Env { frames: vec![HashMap::new()] }
    }

    pub fn push(&mut self) {
        self.frames.push(HashMap::new());
    }

    pub fn pop(&mut self) {
        self.frames.pop();
    }

    pub fn define(&mut self, name: &str, v: Value) {
        self.frames.last_mut().unwrap().insert(name.to_string(), v);
    }

    pub fn assign(&mut self, name: &str, v: Value) -> bool {
        for frame in self.frames.iter_mut().rev() {
            if frame.contains_key(name) {
                frame.insert(name.to_string(), v);
                return true;
            }
        }
        false
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        for frame in self.frames.iter().rev() {
            if let Some(v) = frame.get(name) {
                return Some(v.clone());
            }
        }
        None
    }

    pub fn snapshot(&self) -> Vec<HashMap<String, Value>> {
        self.frames.clone()
    }
}

impl Interp {
    pub fn new() -> Interp {
        Interp {
            eval_depth: 0,
            call_depth: 0,
            exec_depth: 0,
            fns: HashMap::new(),
            test_fns: Vec::new(),
            structs: HashMap::new(),
            variants: HashMap::new(),
            variant_payloads: HashMap::new(),
            enums: HashMap::new(),
            impls: HashMap::new(),
            globals: HashMap::new(),
            components: std::collections::HashSet::new(),
            db_cur_path: "account.db".to_string(),
            ui_defs: std::collections::HashMap::new(),
            ui_handles: 0,
            ui_texts: std::collections::HashMap::new(),
            ui_lists: std::collections::HashMap::new(),
            output: String::new(),
            input_lines: std::collections::VecDeque::new(),
            breakpoints: std::collections::HashSet::new(),
            bp_hits: Vec::new(),
            locs: Vec::new(),
            char_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
            current_fn: String::new(),
            fn_stack: Vec::new(),
        }
    }

    /// 设置断点行号表（调试用）
    pub fn set_locs(&mut self, tokens: &[crate::token::Token]) {
        self.locs = tokens
            .iter()
            .map(|t| (t.span.start, t.loc.line, t.loc.col))
            .collect();
    }

    /// 断点行号（字节偏移 → 1-based 行号）
    fn line_of(&self, byte: usize) -> u32 {
        match self.locs.binary_search_by_key(&byte, |&(b, _, _)| b) {
            Ok(i) => self.locs[i].1,
            Err(0) => 1,
            Err(i) => self.locs[i - 1].1,
        }
    }

    fn stmt_line(&self, s: &Stmt) -> Option<u32> {
        let sp = match s {
            Stmt::Let(ls) => ls.span,
            Stmt::If(ifx) => ifx.span,
            Stmt::While { span, .. } => *span,
            Stmt::For { span, .. } => *span,
            Stmt::Break(sp) | Stmt::Continue(sp) => *sp,
            _ => return None,
        };
        Some(self.line_of(sp.start))
    }

    fn check_breakpoint(&mut self, s: &Stmt, env: &Env) {
        if self.breakpoints.is_empty() {
            return;
        }
        if let Some(line) = self.stmt_line(s) {
            if self.breakpoints.contains(&(line as usize)) {
                let vars: Vec<String> = env
                    .frames
                    .iter()
                    .flat_map(|f| f.iter().map(|(k, v)| format!("{}={}", k, value_short(v))))
                    .collect();
                self.bp_hits.push((line as usize, vars.join(", ")));
            }
        }
    }

    pub fn load(&mut self, program: &ast::Program) {
        for item in &program.items {
            match item {
                Item::Fn(f) => {
                    if f.attributes.iter().any(|a| a == "test") && !self.test_fns.contains(&f.sig.name) {
                        self.test_fns.push(f.sig.name.clone());
                    }
                    self.fns.insert(f.sig.name.clone(), std::rc::Rc::new(f.clone()));
                }
                Item::Struct(s) => {
                    let fields: Vec<(String, Option<ast::Type>)> = s
                        .fields
                        .iter()
                        .map(|f| (f.name.clone(), Some(f.ty.clone())))
                        .collect();
                    self.structs.insert(s.name.clone(), fields);
                }
                Item::Enum(en) => {
                    let names: Vec<String> = en.variants.iter().map(|v| v.name.clone()).collect();
                    self.enums.insert(en.name.clone(), names.clone());
                    // SD-13: 变体载荷类型(缺省返回/缺省构造需要)
                    for v in &en.variants {
                        self.variant_payloads.insert(v.name.clone(), v.payload.clone());
                    }
                    for v in &en.variants {
                        self.variants
                            .insert(v.name.clone(), (en.name.clone(), v.payload.len()));
                    }
                }
                Item::GlobalState(g) => {
                    let v = g.init.as_ref().map(|e| self.eval(&mut Env::new(), e)).unwrap_or(Ok(Value::Unit));
                    match v {
                        Ok(v) => {
                            self.globals.insert(g.name.clone(), v);
                        }
                        Err(e) => {
                            self.output.push_str(&format!("全局初始化错误: {}\n", err_text(&e)));
                        }
                    }
                }
                Item::Ui(u) => {
                    self.components.insert(u.name.clone());
                    self.ui_defs.insert(u.name.clone(), u.clone());
                }
                Item::Impl(i) => {
                    if let crate::ast::Type::Path(p) = &i.self_ty {
                        let ty_name = p.segments.join("::");
                        let methods: Vec<std::rc::Rc<ast::FnDef>> = i
                            .items
                            .iter()
                            .filter_map(|it| match it {
                                Item::Fn(f) => Some(std::rc::Rc::new(f.clone())),
                                _ => None,
                            })
                            .collect();
                        self.impls.entry(ty_name).or_default().extend(methods);
                    }
                }
                Item::Mod(m) => {
                    // flat registration of nested items (module execution)
                    for it in &m.items {
                        self.load_one(it);
                    }
                }
                _ => {}
            }
        }
    }

    fn load_one(&mut self, item: &Item) {
        let fake = ast::Program { items: vec![item.clone()], span: crate::token::Span::new(0, 0) };
        self.load(&fake);
    }

    /// Run fn main (or a named entry). Returns the program's exit value.
    pub fn run_main(&mut self) -> Result<Value, RtError> {
        if let Some(f) = self.fns.get("main").cloned() {
            self.call_fn(&f, &[])
        } else {
            Err(RtError::msg("未找到 main 函数"))
        }
    }

    /// #[test] 函数名列表（源码顺序，含模块内平铺注册的测试）
    pub fn test_names(&self) -> &[String] {
        &self.test_fns
    }

    /// 宿主侧注入全局变量（CLI 实参等）
    pub fn inject_global(&mut self, name: &str, v: Value) {
        self.globals.insert(name.to_string(), v);
    }

    pub fn call_named(&mut self, name: &str, args: Vec<Value>) -> Result<Value, RtError> {
        let f = self.fns.get(name).cloned().ok_or_else(|| RtError::msg(format!("未定义的函数 {}", name)))?;
        self.call_fn(&f, &args)
    }
    // ---- function calls ----

    /// SD-13 省略即缺省: 类型 -> 缺省值(宿主实现, 与 Rust 发射器 default_value 对齐)
    fn default_value_of(&mut self, ty: Option<&ast::Type>) -> Value {
        let Some(t) = ty else { return Value::Unit };
        match t {
            ast::Type::Path(pp) => {
                let name = pp.segments.join("::");
                if let Some(g) = pp.generics.first() {
                    let g0 = g.first();
                    return match name.as_str() {
                        "Vec" => Value::Vec(std::sync::Arc::new(Vec::new())),
                        "Map" => Value::Map(Default::default()),
                        "Option" => Value::Option { some: false, value: Box::new(Value::Unit) },
                        "Result" => Value::Result { ok: true, value: Box::new(g0.and_then(|t2| Some(self.default_value_of(Some(t2)))).unwrap_or(Value::Unit)) },
                        _ => Value::Unit,
                    };
                }
                match name.as_str() {
                    "i32" | "i64" | "u8" | "u16" | "u32" | "u64" | "usize" => Value::Int(0),
                    "f32" | "f64" => Value::Float(0.0),
                    "bool" => Value::Bool(false),
                    "String" | "char" => Value::Str(std::sync::Arc::from(String::new())),
                    _ => {
                        // Named: 结构体(字段缺省) / 枚举(首变体载荷缺省)
                        if let Some(fields) = self.structs.get(&name).cloned() {
                            let vals: Vec<(String, Value)> = fields.iter()
                                .map(|(fn2, ft)| (fn2.clone(), self.default_value_of(ft.as_ref())))
                                .collect();
                            return Value::Struct { ty: name, fields: vals };
                        }
                        if let Some(vs) = self.enums.get(&name).cloned() {
                            if let Some(first) = vs.first() {
                                let pts = self.variant_payloads.get(first).cloned().unwrap_or_default();
                                let payload: Vec<Value> = pts.iter()
                                    .map(|t2| self.default_value_of(Some(t2)))
                                    .collect();
                                return Value::Variant { ty: name, name: first.clone(), payload };
                            }
                        }
                        Value::Unit
                    }
                }
            }
            _ => Value::Unit,
        }
    }

    /// SD-19 注解槽位契约(运行时对应物): 值 v 是否满足注解 ty。返回 None = 相符 / 槽位不可静态
    /// 检查(Option/Result/用户类型/未知名, D16 coerce_dyn 同样放行); Some(消息) = 族别不符。
    /// 规则与 D16 __ck_* 逐条对齐: 标量严格同族(整数各宽度归 i64 族, 不做数值改表示);
    /// Map 只查容器形; Vec 查容器形 + 元素递归(仅元素可静态检查时); 消息文本双路逐字节一致。
    fn contract_violation(&self, v: &Value, ty: &ast::Type) -> Option<String> {
        fn family(t: &ast::Type) -> Option<Fam> {
            match t {
                ast::Type::Path(pp) => {
                    let name = pp.segments.join("::");
                    let g = pp.generics.first();
                    match (name.as_str(), g) {
                        ("i32" | "i64" | "u8" | "u16" | "u32" | "u64" | "usize", None) => Some(Fam::I),
                        ("f32" | "f64", _) => Some(Fam::F),
                        ("bool", _) => Some(Fam::B),
                        ("String" | "char", _) => Some(Fam::S),
                        ("Map", _) => Some(Fam::Map),
                        ("Vec", g) => Some(Fam::Vec(g.and_then(|g| g.first()).map(|t| Box::new(t.clone())))),
                        ("i32" | "i64" | "u8" | "u16" | "u32" | "u64" | "usize", Some(_)) => Some(Fam::I),
                        _ => None,
                    }
                }
                ast::Type::Ref { ty, .. } => family(ty),
                _ => None,
            }
        }
        let msg = |want: &str| Some(format!("注解契约不符: 期望 {}, 实得 {}", want, v.display()));
        match family(ty)? {
            Fam::I => if matches!(v, Value::Int(_)) { None } else { msg("i64") },
            Fam::F => if matches!(v, Value::Float(_)) { None } else { msg("f64") },
            Fam::B => if matches!(v, Value::Bool(_)) { None } else { msg("bool") },
            Fam::S => if matches!(v, Value::Str(_)) { None } else { msg("String") },
            Fam::Map => if matches!(v, Value::Map(_)) { None } else { msg("Map") },
            Fam::Vec(elem) => {
                let Value::Vec(items) = v else { return msg("Vec") };
                // 元素可静态检查(标量/Map/嵌套 Vec)时逐元素深查; 其余只查容器形
                if let Some(et) = elem {
                    if family(et.as_ref()).is_some() {
                        for x in items.iter() {
                            if let Some(m) = self.contract_violation(x, et.as_ref()) {
                                return Some(m);
                            }
                        }
                    }
                }
                None
            }
        }
    }

    /// 在注解槽位上强制契约; 违约 = 运行时错误(D16 __ck_* 同消息, exit 101)
    fn enforce_contract(&self, v: &Value, ty: &ast::Type) -> Result<(), RtError> {
        match self.contract_violation(v, ty) {
            Some(msg) => Err(RtError::msg(msg)),
            None => Ok(()),
        }
    }

    fn call_fn(&mut self, f: &ast::FnDef, args: &[Value]) -> Result<Value, RtError> {
        self.call_depth += 1;
        if self.call_depth > 50000 {
            self.call_depth -= 1;
            return Err(RtError::msg(format!("函数调用深度超限(500): {}", f.sig.name)));
        }
        let prev = self.current_fn.clone();
        self.fn_stack.push(prev.clone());
        self.current_fn = f.sig.name.clone();
        let r = self.call_fn_inner(f, args);
        self.current_fn = prev;
        self.fn_stack.pop();
        self.call_depth -= 1;
        r
    }

    /// 当前函数调用栈（错误诊断用）
    fn fn_context(&self) -> String {
        let start = if self.fn_stack.len() > 3 { self.fn_stack.len() - 3 } else { 0 };
        let mut names: Vec<String> = Vec::new();
        for i in start..self.fn_stack.len() {
            if !self.fn_stack[i].is_empty() {
                names.push(self.fn_stack[i].clone());
            }
        }
        if !self.current_fn.is_empty() && names.last().map(|n| n != &self.current_fn).unwrap_or(true) {
            names.push(self.current_fn.clone());
        }
        names.join(" <- ")
    }

    fn call_fn_inner(&mut self, f: &ast::FnDef, args: &[Value]) -> Result<Value, RtError> {
        if f.is_extern {
            // FFI：extern 声明无函数体，符号由外部 C 提供 —— 仅原生运行时支持
            return Err(RtError::msg(format!(
                "extern 函数 {} 仅原生运行时支持（aine build + C 实现）",
                f.sig.name
            )));
        }
        let mut env = Env::new();
        for (i, p) in f.sig.params.iter().enumerate() {
            let v = args.get(i).cloned().unwrap_or(Value::Unit);
            if let Some(t) = &p.ty {
                self.enforce_contract(&v, t)?;
            }
            env.define(&p.name, v);
        }
        let mut defers: Vec<Expr> = Vec::new();
        // D13: defer 在所有退出路径(正常/early return/panic 冒泡/? 传播)按 LIFO 执行。
        // 此前 Err 分支直接返回, defers 被丢弃(df.aine 实测违反 D13)。
        let result = match self.exec_block(&mut env, &f.body, &mut defers) {
            Ok((cf, tail_val)) => {
                match cf {
                    ControlFlow::Return(v) => {
                        if let Some(t) = &f.sig.ret {
                            self.enforce_contract(&v, t)?;
                        }
                        Ok(v)
                    }
                    // SD-13 省略即缺省: 非Unit声明型落空 -> 缺省值(无注解 = Unit 现状不变)
                    _ => {
                        if let (Some(t), false) = (&f.sig.ret, matches!(tail_val, Value::Unit)) {
                            self.enforce_contract(&tail_val, t)?;
                        }
                        // 落空(tail_val=Unit)才补缺省; 尾表达式的值原样保留
                        if matches!(tail_val, Value::Unit) && f.sig.ret.is_some() {
                            Ok(self.default_value_of(f.sig.ret.as_ref()))
                        } else {
                            Ok(tail_val)
                        }
                    }
                }
            }
            // ? on an Err inside this function makes the function return Err
            Err(RtError::Propagate(v)) => Ok(Value::Result { ok: false, value: Box::new(v) }),
            // return executed inside a nested expression block
            Err(RtError::Return(v)) => {
                if let Some(t) = &f.sig.ret {
                    self.enforce_contract(&v, t)?;
                }
                Ok(v)
            }
            Err(e) => Err(e),
        };
        // defer 自身出错 = abort 语义(D13): 立即以 defer 的错误终止, 剩余 defer 跳过
        self.run_defers(&mut env, &mut defers)?;
        result
    }

    /// UI 运行时：执行组件的 render 块，控件调用求值为缩进树（终端渲染）。
    /// @state 读取走组件状态存储；事件回调（尾块闭包）不自动触发（由事件驱动）。
    fn render_component(&mut self, name: &str) -> String {
        let Some(u) = self.ui_defs.get(name).cloned() else {
            return format!("(未找到组件 {})", name);
        };
        let mut env = Env::new();
        // @state 初始化（组件状态存储）
        let mut state_frame: HashMap<String, Value> = HashMap::new();
        for st in &u.states {
            if let Some(init) = &st.init {
                let v = self.eval(&mut env, init).unwrap_or(Value::Unit);
                let n = st.pat.ident_name().unwrap_or_default();
                state_frame.insert(n.clone(), v.clone());
                env.define(&n, v);
            }
        }
        let mut out = String::new();
        if let Some(render) = &u.render {
            if std::env::var("AINE_UI_DEBUG").is_ok() {
                eprintln!("RENDER stmts={} first={:?}", render.stmts.len(), render.stmts.first());
            }
            self.render_block(&mut env, render, 0, &mut out, true);
        }
        // 状态摘要
        let mut keys: Vec<&String> = state_frame.keys().collect();
        keys.sort();
        let mut sv: Vec<String> = Vec::new();
        for k in keys {
            sv.push(format!("{}={}", k, value_short(state_frame.get(k).unwrap())));
        }
        if !sv.is_empty() {
            out.push_str(&format!("[state] {}\n", sv.join(", ")));
        }
        out
    }

    fn render_block(&mut self, env: &mut Env, b: &ast::Block, depth: usize, out: &mut String, evaluate: bool) {
        for st in &b.stmts {
            self.render_stmt(env, st, depth, out, evaluate);
        }
        // 块尾表达式（render 块的最后一句控件调用被解析为 tail）
        if let Some(t) = &b.tail {
            self.render_expr(env, t, depth, out, evaluate);
        }
    }

    fn render_stmt(&mut self, env: &mut Env, s: &Stmt, depth: usize, out: &mut String, evaluate: bool) {
        match s {
            Stmt::Expr(e) => {
                self.render_expr(env, e, depth, out, evaluate);
            }
            _ => {}
        }
    }

    /// 控件调用：Text(...) / Column { 子控件 }（尾块闭包 → 子控件求值）
    fn render_expr(&mut self, env: &mut Env, e: &Expr, depth: usize, out: &mut String, evaluate: bool) {
        if let Expr::Call { callee, args, .. } = e {
            let widget = match &**callee {
                Expr::Ident { name, .. } => name.clone(),
                _ => String::new(),
            };
            let widgets = ["Text", "Button", "TextInput", "List", "Row", "Column", "ListItem"];
            if widgets.contains(&widget.as_str()) {
                let pad = "  ".repeat(depth);
                // 参数摘要（跳过尾块闭包）
                let mut params: Vec<String> = Vec::new();
                let mut children: Option<ast::Block> = None;
                for a in args {
                    match &a.expr {
                        Expr::Closure { body, .. } => {
                            if let Expr::Block(b) = &**body {
                                children = Some(b.as_ref().clone());
                            }
                        }
                        other => {
                            let v = self.eval(env, other).unwrap_or(Value::Unit);
                            params.push(value_short(&v));
                        }
                    }
                }
                out.push_str(&format!("{}{}({})\n", pad, widget, params.join(", ")));
                if let Some(c) = children {
                    self.render_block(env, &c, depth + 1, out, false);
                }
                return;
            }
        }
        // 非控件表达式：仅顶层求值（副作用语句如赋值）；回调块内跳过（事件驱动）
        if evaluate {
            let _ = self.eval(env, e);
        }
    }

    fn run_defers(&mut self, env: &mut Env, defers: &mut Vec<Expr>) -> Result<(), RtError> {
        while let Some(e) = defers.pop() {
            self.eval(env, &e)?;
        }
        Ok(())
    }

    fn call_closure(&mut self, c: &Value, args: &[Value]) -> Result<Value, RtError> {
        if let Value::Closure { params, body, captured } = c {
            let mut env = Env { frames: captured.clone() };
            env.push();
            for (i, p) in params.iter().enumerate() {
                let v = args.get(i).cloned().unwrap_or(Value::Unit);
                env.define(p, v);
            }
            match self.exec_expr_stmt(&mut env, body) {
                Ok((ControlFlow::Return(v), _)) => Ok(v),
                Ok((_, v)) => Ok(v),
                Err(RtError::Return(v)) => Ok(v),
                Err(e) => Err(e),
            }
        } else {
            Err(RtError::msg("调用非闭包值"))
        }
    }

    /// 语句形/块尾 match 的求值: 臂体经块语义执行,
    /// break/continue/return 以 ControlFlow 上抛(不再被静默吞掉)
    fn eval_match_flow(&mut self, env: &mut Env, scrutinee: &Expr, arms: &[crate::ast::MatchArm], defers: &mut Vec<Expr>) -> Result<(ControlFlow, Value), RtError> {
        let sv = self.eval(env, scrutinee)?;
        for arm in arms {
            if self.pattern_matches(env, &arm.pat, &sv)? {
                env.push();
                let (cf, v) = match &arm.value {
                    Expr::Block(b) => self.exec_block(env, b, defers)?,
                    other => {
                        let v = self.eval(env, other)?;
                        (ControlFlow::Ok, v)
                    }
                };
                env.pop();
                return Ok((cf, v));
            }
        }
        Err(RtError::msg(format!("M1 scrut={:?} fn={}", sv, self.current_fn)))
    }

    /// Execute an expression as a statement (handles return inside closures).
    fn exec_expr_stmt(&mut self, env: &mut Env, e: &Expr) -> Result<(ControlFlow, Value), RtError> {
        match e {
            Expr::Match { scrutinee, arms, .. } => {
                let mut no_defers: Vec<Expr> = Vec::new();
                return self.eval_match_flow(env, scrutinee, arms, &mut no_defers);
            }
            Expr::Block(b) => {
                let mut defers = Vec::new();
                env.push();
                let r = self.exec_block(env, b, &mut defers)?;
                env.pop();
                self.run_defers(env, &mut defers)?;
                Ok(r)
            }
            _ => {
                let v = self.eval(env, e)?;
                Ok((ControlFlow::Ok, v))
            }
        }
    }

    /// SD-16 无头 UI: ui{} 块声明式遍历 — 控件调用分配句柄(不进普通调用路径),
    /// Input 第二参 / List 第一参为具名 @global 时注入句柄, Window 尾随块 = 子控件作用域。
    /// 非控件语句正常执行(与发射器 ui_stmts 同构)。
    fn ui_decl_stmts(&mut self, env: &mut Env, stmts: &[Stmt], defers: &mut Vec<Expr>) -> Result<Value, RtError> {
        let mut last = Value::Unit;
        for st in stmts {
            match st {
                Stmt::Expr(e) => { last = self.ui_decl_expr(env, e, defers)?; }
                other => {
                    self.exec_stmt(env, other, defers)?;
                }
            }
        }
        Ok(last)
    }

    fn ui_decl_expr(&mut self, env: &mut Env, e: &Expr, defers: &mut Vec<Expr>) -> Result<Value, RtError> {
        if let Expr::Call { callee, args, .. } = e {
            if let Expr::Ident { name, .. } = &**callee {
                let widget: &str = name;
                let is_widget = matches!(widget,
                    "Window" | "Text" | "Input" | "Button" | "List" | "Panel"
                    | "Row" | "Column" | "TextInput" | "ListItem" | "Dialog" | "Image");
                if is_widget {
                    // 求值非闭包实参(字符串/数字等), 闭包(子块/回调)单独递归
                    let mut vals: Vec<Value> = Vec::new();
                    for a in args {
                        if matches!(&a.expr, Expr::Closure { .. }) { continue; }
                        vals.push(self.eval(env, &a.expr)?);
                    }
                    self.ui_handles += 1;
                    let h = self.ui_handles;
                    let bind: Option<String> = match widget {
                        // Input(placeholder, "全局名") / List("全局名"): 具名 @global 句柄注入
                        "Input" => vals.get(1).and_then(|v| match v { Value::Str(s) => Some(s.to_string()), _ => None }),
                        "List" => vals.first().and_then(|v| match v { Value::Str(s) => Some(s.to_string()), _ => None }),
                        _ => None,
                    };
                    if let Some(g) = bind {
                        if self.globals.contains_key(&g) {
                            self.globals.insert(g, Value::Int(h));
                        }
                    }
                    if widget == "Text" {
                        if let Some(t) = vals.first() {
                            self.ui_texts.insert(h, t.display());
                        }
                    }
                    // Window 的尾随块 = 子控件作用域(递归声明式遍历; 末位子控件会被提升为块 tail)
                    if widget == "Window" {
                        for a in args {
                            if let Expr::Closure { body, .. } = &a.expr {
                                if let Expr::Block(cb) = &**body {
                                    self.ui_decl_stmts(env, &cb.stmts, defers)?;
                                    if let Some(t) = &cb.tail {
                                        let _ = self.ui_decl_expr(env, t, defers)?;
                                    }
                                }
                            }
                        }
                    }
                    return Ok(Value::Int(h));
                }
            }
        }
        self.eval(env, e)
    }

    /// Execute a block's statements; returns the control flow and the
    /// value of the last expression (the block's value).
    fn exec_block(&mut self, env: &mut Env, b: &ast::Block, defers: &mut Vec<Expr>) -> Result<(ControlFlow, Value), RtError> {
        self.exec_depth += 1;
        if self.exec_depth > 50000 {
            self.exec_depth -= 1;
            return Err(RtError::msg(format!("执行块深度超限(2000)")));
        }
        let r = self.exec_block_inner(env, b, defers);
        self.exec_depth -= 1;
        return r;
    }

    fn exec_block_inner(&mut self, env: &mut Env, b: &ast::Block, defers: &mut Vec<Expr>) -> Result<(ControlFlow, Value), RtError> {
        // SD-18 块尾 if-else 提升为值: 无尾且末句为带 else 的 if → 分支块值即块值。
        // 与 Rust 发射器"尾随 If 提升(要求双分支)"同规则; AST 不变(仅求值语义), parse_diff 安全。
        // 此前: 臂块值 = Unit → Unit 真值恒真, 与 C 产物恒 0 分裂(W53/自举 l_is_enum 形态)。
        // 提升时末句 if 不再走语句循环(否则副作用双执行 — 解析器 i+=1 双推进首曝)。
        let lift_final_if = b.tail.is_none()
            && matches!(b.stmts.last(), Some(Stmt::If(ifx)) if ifx.else_branch.is_some());
        let stmt_end = if lift_final_if { b.stmts.len() - 1 } else { b.stmts.len() };
        for s in &b.stmts[..stmt_end] {
            let cf = self.exec_stmt(env, s, defers)?;
            match cf {
                ControlFlow::Ok => {}
                other => return Ok((other, Value::Unit)),
            }
        }
        let tail_val = if let Some(tail) = &b.tail {
            // 块尾 match: break/continue 需上抛(不能走普通 eval)
            if let Expr::Match { scrutinee, arms, .. } = &**tail {
                let (cf2, v2) = self.eval_match_flow(env, scrutinee, arms, defers)?;
                match cf2 {
                    ControlFlow::Ok => v2,
                    other => return Ok((other, Value::Unit)),
                }
            } else {
                match self.eval(env, tail) {
                    Err(RtError::Return(v)) => {
                        let rv = v.clone();
                        return Ok((ControlFlow::Return(v), rv));
                    }
                    other => other?,
                }
            }
        } else if lift_final_if {
            if let Some(Stmt::If(ifx)) = b.stmts.last() {
                let cond = self.eval(env, &ifx.cond)?;
                if self.truthy(&cond) {
                    let (cf2, v2) = self.exec_block(env, &ifx.then_branch, defers)?;
                    match cf2 {
                        ControlFlow::Ok => v2,
                        other => return Ok((other, Value::Unit)),
                    }
                } else if let Some(eb) = &ifx.else_branch {
                    match &**eb {
                        Expr::Block(eb2) => {
                            let (cf2, v2) = self.exec_block(env, eb2, defers)?;
                            match cf2 {
                                ControlFlow::Ok => v2,
                                other => return Ok((other, Value::Unit)),
                            }
                        }
                        Expr::If(nested) => {
                            // else-if 链: 合成单句块走 exec_block → 提升规则递归生效(链值逐层上浮)
                            let inner = ast::Block {
                                stmts: vec![Stmt::If(Box::new((**nested).clone()))],
                                tail: None,
                                span: ifx.span,
                            };
                            let (cf2, v2) = self.exec_block(env, &inner, defers)?;
                            match cf2 {
                                ControlFlow::Ok => v2,
                                other => return Ok((other, Value::Unit)),
                            }
                        }
                        _ => Value::Unit,
                    }
                } else {
                    Value::Unit
                }
            } else {
                Value::Unit
            }
        } else {
            Value::Unit
        };
        Ok((ControlFlow::Ok, tail_val))
    }

    fn exec_stmt(&mut self, env: &mut Env, s: &Stmt, defers: &mut Vec<Expr>) -> Result<ControlFlow, RtError> {
        self.check_breakpoint(s, env);
        match s {
            Stmt::Let(ls) => {
                let v = ls.init.as_ref().map(|e| self.eval(env, e)).transpose()?.unwrap_or(Value::Unit);
                if let Some(t) = &ls.ty {
                    self.enforce_contract(&v, t)?;
                }
                if let Some(name) = ls.pat.ident_name() {
                    env.define(&name, v);
                }
                Ok(ControlFlow::Ok)
            }
            Stmt::Expr(e) => {
                // 语句形 match: 臂体经 exec_block 求值, break/continue 需要
                // 向上传播(普通 eval 只返回 Value, 会静默吞掉循环控制流)
                if let Expr::Match { scrutinee, arms, .. } = &**e {
                        let sv = self.eval(env, scrutinee)?;
                    for arm in arms {
                        if self.pattern_matches(env, &arm.pat, &sv)? {
                            env.push();
                            let (cf, _v) = match &arm.value {
                                Expr::Block(b) => self.exec_block(env, b, defers)?,
                                other => {
                                    let v = self.eval(env, other)?;
                                    (ControlFlow::Ok, v)
                                }
                            };
                            env.pop();
                            return Ok(cf);
                        }
                    }
                    return Err(RtError::msg("match M2 未匹配任何分支"));
                }
                match self.eval(env, e) {
                    Err(RtError::Return(v)) => Ok(ControlFlow::Return(v)),
                    other => {
                        other?;
                        Ok(ControlFlow::Ok)
                    }
                }
            }
            Stmt::Return(v) => {
                let val = v.as_ref().map(|e| self.eval(env, e)).transpose()?.unwrap_or(Value::Unit);
                Ok(ControlFlow::Return(val))
            }
            Stmt::If(ifexpr) => {
                let cond = self.eval(env, &ifexpr.cond)?;
                if self.truthy(&cond) {
                    env.push();
                    let (cf, _) = self.exec_block(env, &ifexpr.then_branch, defers)?;
                    env.pop();
                    return Ok(cf);
                } else if let Some(e) = &ifexpr.else_branch {
                    match &**e {
                        Expr::Block(b) => {
                            env.push();
                            let (cf, _) = self.exec_block(env, b, defers)?;
                            env.pop();
                            return Ok(cf);
                        }
                        Expr::If(nested) => {
                            let inner = Stmt::If(Box::new((**nested).clone()));
                            return self.exec_stmt(env, &inner, defers);
                        }
                        other => {
                            self.eval(env, other)?;
                        }
                    }
                }
                Ok(ControlFlow::Ok)
            }
            Stmt::While { cond, body, .. } => {
                loop {
                    let c = self.eval(env, cond)?;
                    if !self.truthy(&c) {
                        break;
                    }
                    env.push();
                    let (cf, _) = self.exec_block(env, body, defers)?;
                    env.pop();
                    match cf {
                        ControlFlow::Break => break,
                        ControlFlow::Continue => continue,
                        ControlFlow::Return(_) => return Ok(cf),
                        ControlFlow::Ok => {}
                    }
                }
                Ok(ControlFlow::Ok)
            }
            Stmt::For { pat, iter, body, .. } => {
                let it = self.eval(env, iter)?;
                let items: Vec<Value> = match &it {
                    Value::Vec(items) => items.iter().cloned().collect(),
                    Value::Range { start, end } => (*start..*end).map(|i| Value::Int(i)).collect(),
                    Value::Str(s) => s.chars().map(|c| Value::Str(c.to_string().into())).collect(),
                    _ => Vec::new(),
                };
                for item in items {
                    env.push();
                    if let Some(name) = pat.ident_name() {
                        env.define(&name, item);
                    }
                    let (cf, _) = self.exec_block(env, body, defers)?;
                    env.pop();
                    match cf {
                        ControlFlow::Break => break,
                        ControlFlow::Continue => continue,
                        ControlFlow::Return(_) => return Ok(cf),
                        ControlFlow::Ok => {}
                    }
                }
                Ok(ControlFlow::Ok)
            }
            Stmt::Break(_) => Ok(ControlFlow::Break),
            Stmt::Continue(_) => Ok(ControlFlow::Continue),
            Stmt::Defer(e) => {
                defers.push((**e).clone());
                Ok(ControlFlow::Ok)
            }
            Stmt::TryCatch(tc) => {
                env.push();
                let mut d = Vec::new();
                let try_cf = self.exec_block(env, &tc.try_block, &mut d).map(|(cf, _)| cf);
                env.pop();
                self.run_defers(env, &mut d).ok();
                match try_cf {
                    Ok(cf) => Ok(cf),
                    Err(err) => {
                        if let Some(p) = &tc.catch_param {
                            env.push();
                            let err_val = err_value(&err);
                            env.define(&p.name, err_val);
                            let (cf, _) = self.exec_block(env, &tc.catch_block, defers)?;
                            env.pop();
                            Ok(cf)
                        } else {
                            Err(err)
                        }
                    }
                }
            }
            Stmt::Block(b) => {
                env.push();
                let (cf, _) = self.exec_block(env, b, defers)?;
                env.pop();
                Ok(cf)
            }
        }
    }

    fn truthy(&self, v: &Value) -> bool {
        match v {
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Option { some, .. } => *some,
            Value::Result { ok, .. } => *ok,
            _ => true,
        }
    }
    // ---- expressions ----

    fn eval(&mut self, env: &mut Env, e: &Expr) -> Result<Value, RtError> {
        self.eval_depth += 1;
        if self.eval_depth > 100000 {
            self.eval_depth -= 1;
            return Err(RtError::msg(format!("解释器递归深度超限(3000)")));
        }
        let r = self.eval_inner(env, e);
        self.eval_depth -= 1;
        return r;
    }

    fn eval_inner(&mut self, env: &mut Env, e: &Expr) -> Result<Value, RtError> {
        match e {
            Expr::Int(i) => Ok(Value::Int(*i)),
            Expr::Float(f) => Ok(Value::Float(*f)),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Str(s) => Ok(Value::Str(s.clone().into())),
            Expr::FmtStr(s) => self.eval_fmt(env, s),
            Expr::Ident { name, .. } => {
                // builtin None value
                if name == "None" {
                    return Ok(Value::Option { some: false, value: Box::new(Value::Unit) });
                }
                // zero-arity enum variant as a value (e.g. JNull)
                if let Some((ty, arity)) = self.variants.get(name).cloned() {
                    if arity == 0 {
                        return Ok(Value::Variant { ty, name: name.clone(), payload: Vec::new() });
                    }
                }
                if name == "Map" {
                    return Ok(Value::MapType);
                }
                // 词法作用域优先于内建哨兵: `db`/`http`/结构体名/组件名作值只是"名字没绑定时"
                // 的兜底。此前哨兵判断在环境查找之前, 任何叫 db 的局部变量都会被吞成 Nil
                // (自举 transpiler 的 `let db = desugar_closures(...)` 即踩中, W56 根因)。
                if let Some(v) = env.get(name) {
                    return Ok(v);
                }
                if let Some(v) = self.globals.get(name) {
                    return Ok(v.clone());
                }
                if name == "db" || name == "http" || self.structs.contains_key(name) {
                    return Ok(Value::Nil);
                }
                if self.components.contains(name) {
                    // 组件名作值：以名字字符串承载（run_ui(Counter) 用）
                    return Ok(Value::Str(name.clone().into()));
                }
                if let Some(f) = self.fns.get(name) {
                    Ok(Value::Closure {
                        params: f.sig.params.iter().map(|p| p.name.clone()).collect(),
                        body: Box::new(Expr::Block(Box::new(f.body.clone()))),
                        captured: env.snapshot(),
                    })
                } else {
                    Err(RtError::msg(format!("未定义的名称 '{}'", name)))
                }
            }
            Expr::Path(p) => {
                Err(RtError::msg(format!("未定义的值 '{}'", p.segments.join("::"))))
            }
            Expr::Array(items) => {
                let mut vals = Vec::new();
                for i in items {
                    vals.push(self.eval(env, i)?);
                }
                Ok(Value::Vec(vals.into()))
            }
            Expr::Tuple(items) => {
                let mut vals = Vec::new();
                for i in items {
                    vals.push(self.eval(env, i)?);
                }
                if vals.len() == 1 {
                    Ok(vals.remove(0))
                } else {
                    Ok(Value::Tuple(vals))
                }
            }
            Expr::StructLit { name, fields } => {
                let mut vals = Vec::new();
                for (fname, fexpr) in fields {
                    vals.push((fname.clone(), self.eval(env, fexpr)?));
                }
                // SD-13 省略即缺省: 省略字段按声明型补缺省(此前 Nil)
                let ty_name = name.segments.join("::");
                if let Some(declared) = self.structs.get(&ty_name).cloned() {
                    for (dfn, dft) in &declared {
                        if !vals.iter().any(|(vn, _)| vn == dfn) {
                            vals.push((dfn.clone(), self.default_value_of(dft.as_ref())));
                        }
                    }
                }
                Ok(Value::Struct { ty: ty_name, fields: vals })
            }
            Expr::Unary { op, expr } => {
                let v = self.eval(env, expr)?;
                match op {
                    crate::ast::UnOp::Neg => match v {
                        Value::Int(i) => {
                            // W41: i64::MIN 取负 = 溢出 panic(与 al_wneg 对齐)
                            if i == i64::MIN {
                                return Err(RtError::msg("取负溢出: i64 最小值"));
                            }
                            Ok(Value::Int(-i))
                        }
                        Value::Float(f) => Ok(Value::Float(-f)),
                        _ => Err(RtError::msg("一元负号要求数值")),
                    },
                    crate::ast::UnOp::Not => match v {
                        Value::Bool(b) => Ok(Value::Bool(!b)),
                        _ => Err(RtError::msg("! 要求 bool")),
                    },
                    _ => Ok(v),
                }
            }
            Expr::Binary { op, lhs, rhs } => self.eval_binary(op, lhs, rhs, env),
            Expr::Assign { op, target, value } => {
                let v = self.eval(env, value)?;
                let name = match &**target {
                    Expr::Ident { name, .. } => name.clone(),
                    // v[i] = x / m[k] = v：值语义下的原地写入（重建副本后重绑定）
                    Expr::Index { base, index } => {
                        let name = match &**base {
                            Expr::Ident { name, .. } => name.clone(),
                            _ => {
                                return Err(RtError::msg(
                                    "索引赋值目标必须是变量（let mut 声明），不支持嵌套路径",
                                ))
                            }
                        };
                        let iv = self.eval(env, index)?;
                        let idx = int_of(&iv);
                        let cur = env
                            .get(&name)
                            .or_else(|| self.globals.get(&name).cloned())
                            .ok_or_else(|| RtError::msg(format!("未定义的变量 '{}'", name)))?;
                        match cur {
                            Value::Vec(items) => {
                                if idx < 0 || idx as usize >= items.len() {
                                    return Err(RtError::msg(format!(
                                        "索引越界: idx={} len={} 于函数 {}",
                                        idx,
                                        items.len(),
                                        self.fn_context()
                                    )));
                                }
                                let mut new_items = (*items).clone();
                                match op {
                                    crate::ast::AssignOp::Assign => new_items[idx as usize] = v.clone(),
                                    _ => {
                                        let cur_e = new_items[idx as usize].clone();
                                        let r = self.arith(op, &cur_e, &v)?;
                                        new_items[idx as usize] = r;
                                    }
                                }
                                let newv = Value::Vec(std::sync::Arc::new(new_items));
                                if !env.assign(&name, newv.clone()) {
                                    if self.globals.contains_key(&name) {
                                        self.globals.insert(name.clone(), newv.clone());
                                    }
                                }
                                return Ok(v);
                            }
                            Value::Map(entries) => {
                                let key = match &iv {
                                    Value::Str(s) => s.to_string(),
                                    other => {
                                        return Err(RtError::msg(format!(
                                            "Map 键必须是 String，实际是 {}",
                                            other.display()
                                        )))
                                    }
                                };
                                let val = match op {
                                    crate::ast::AssignOp::Assign => v.clone(),
                                    _ => {
                                        let cur_e = entries
                                            .iter()
                                            .find(|(k, _)| *k == key)
                                            .map(|(_, val)| val.clone())
                                            .unwrap_or(Value::Int(0));
                                        self.arith(op, &cur_e, &v)?
                                    }
                                };
                                let mut new_entries = entries.clone();
                                match new_entries.iter_mut().find(|(k, _)| *k == key) {
                                    Some(slot) => slot.1 = val,
                                    None => new_entries.push((key, val)),
                                }
                                let newv = Value::Map(new_entries);
                                if !env.assign(&name, newv.clone()) {
                                    if self.globals.contains_key(&name) {
                                        self.globals.insert(name.clone(), newv.clone());
                                    }
                                }
                                return Ok(v);
                            }
                            Value::Str(_) => {
                                return Err(RtError::msg(
                                    "字符串是整体值，不支持局部写入；请用切片拼接构造新串（s[0..i] + x + s[i+1..]）",
                                ))
                            }
                            other => {
                                return Err(RtError::msg(format!(
                                    "该值不支持索引赋值: {}",
                                    other.display()
                                )))
                            }
                        }
                    }
                    Expr::Field { base, field, .. } => {
                        // s.x = 99：结构体字段赋值（重建副本后重绑定）
                        let name = match &**base {
                            Expr::Ident { name, .. } => name.clone(),
                            _ => {
                                return Err(RtError::msg(
                                    "字段赋值目标必须是变量（let 声明），不支持嵌套路径",
                                ))
                            }
                        };
                        let cur = env
                            .get(&name)
                            .ok_or_else(|| RtError::msg(format!("未定义的变量 '{}'", name)))?;
                        let new_val = match op {
                            crate::ast::AssignOp::Assign => v.clone(),
                            _ => {
                                let cur_f = match &cur {
                                    Value::Struct { fields, .. } => {
                                        fields.iter().find(|(k, _)| k == field)
                                            .map(|(_, val)| val.clone())
                                            .unwrap_or(Value::Unit)
                                    }
                                    _ => Value::Unit,
                                };
                                self.arith(op, &cur_f, &v)?
                            }
                        };
                        let newv = match cur {
                            Value::Struct { ty, fields, .. } => {
                                let mut new_fields: Vec<(String, Value)> = fields.iter()
                                    .map(|(k, val)| (k.clone(), val.clone())).collect();
                                let mut found = false;
                                for slot in new_fields.iter_mut() {
                                    if slot.0 == *field {
                                        slot.1 = new_val.clone();
                                        found = true;
                                    }
                                }
                                if !found { new_fields.push((field.clone(), new_val.clone())); }
                                Value::Struct { ty, fields: new_fields }
                            }
                            _ => {
                                return Err(RtError::msg(format!(
                                    "字段赋值目标必须是 struct，实际是 {}",
                                    cur.display()
                                )))
                            }
                        };
                        if !env.assign(&name, newv.clone()) {
                            if self.globals.contains_key(&name) {
                                self.globals.insert(name.clone(), newv.clone());
                            }
                        }
                        return Ok(v);
                    }
                    _ => return Err(RtError::msg("赋值目标必须是变量")),
                };
                let current = env.get(&name).or_else(|| self.globals.get(&name).cloned());
                match op {
                    crate::ast::AssignOp::Assign => {
                        // 全局写回: env 不含该名(函数内赋 @global)时落 self.globals
                        // (此前静默丢弃 —— awen page_flow placed 全空的数据丢失根因)
                        if !env.assign(&name, v.clone()) {
                            if self.globals.contains_key(&name) {
                                self.globals.insert(name.clone(), v.clone());
                            }
                        }
                        Ok(v)
                    }
                    _ => {
                        let cur = current.unwrap_or(Value::Int(0));
                        let result = self.arith(op, &cur, &v)?;
                        if !env.assign(&name, result.clone()) {
                            if self.globals.contains_key(&name) {
                                self.globals.insert(name.clone(), result.clone());
                            }
                        }
                        Ok(result)
                    }
                }
            }
            Expr::Call { callee, args, .. } => self.eval_call(env, callee, args),
            Expr::Field { base, field, .. } => {
                let b = self.eval(env, base)?;
                match b {
                    Value::Struct { ty, fields } => {
                        let names: String = fields.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ");
                        fields
                            .into_iter()
                            .find(|(n, _)| n == field)
                            .map(|(_, v)| v)
                            .ok_or_else(|| {
                                RtError::msg(format!(
                                    "结构体 '{}' 没有字段 '{}'（现有字段: {}）",
                                    ty, field, names
                                ))
                            })
                    }
                    other => Err(RtError::msg(format!(
                        "类型 {} 的值没有字段 '{}'",
                        other.type_name(),
                        field
                    ))),
                }
            }
            Expr::Index { base, index } => {
                let b = self.eval(env, base)?;
                let i = self.eval(env, index)?;
                if let Value::Range { start, end } = i {
                    let (s, e) = (start.max(0) as usize, end.max(0) as usize);
                    return match b {
                        Value::Str(sv) => {
                            let chars = self.chars_of(&sv);
                            if e > chars.len() {
                                return Err(RtError::msg("字符串切片越界"));
                            }
                            let sub: String = chars[s.min(chars.len())..e].iter().collect();
                            Ok(Value::Str(sub.into()))
                        }
                        Value::Vec(items) => {
                            if e > items.len() {
                                return Err(RtError::msg("切片越界"));
                            }
                            Ok(Value::Vec(items[s.min(items.len())..e].to_vec().into()))
                        }
                        _ => Err(RtError::msg("该值不可切片")),
                    };
                }
                // m["key"]：String 索引仅用于 Map（与 m["k"] = v 写入对称）
                if let Value::Str(key) = i {
                    return match b {
                        Value::Map(entries) => entries
                            .iter()
                            .find(|(k, _)| k.as_str() == key.as_ref())
                            .map(|(_, v)| v.clone())
                            .ok_or_else(|| {
                                RtError::msg(format!("Map 中不存在键 '{}'（于函数 {}）", key, self.fn_context()))
                            }),
                        _ => Err(RtError::msg("String 索引仅用于 Map；Vec/字符串索引必须是整数")),
                    };
                }
                let idx = match i {
                    Value::Int(i) => i as usize,
                    _ => return Err(RtError::msg("索引必须是整数")),
                };
                match b {
                    Value::Vec(items) => items
                        .get(idx)
                        .cloned()
                        .ok_or_else(|| {
                            let bdisp: String = items.iter().map(|v| v.display()).collect::<Vec<_>>().join(", ");
                            let bshow: String = if bdisp.len() > 120 { bdisp[..120].to_string() } else { bdisp };
                            // 用户面向：默认只给 idx/len/内容/函数栈；宿主机栈帧仅在
                            // FLOWC_RT_BACKTRACE=1 时追加（调试解释器自身才需要）
                            let mut msg = format!("索引越界: idx={} len={} vec=[{}] 于函数 {}",
                                idx, items.len(), bshow, self.fn_context());
                            if std::env::var("FLOWC_RT_BACKTRACE").as_deref() == Ok("1") {
                                msg.push_str(&format!("\n{}", std::backtrace::Backtrace::force_capture()));
                            }
                            RtError::msg(msg)
                        }),
                    Value::Str(s) => {
                        let chars = self.chars_of(&s);
                        if let Some(c) = chars.get(idx) {
                            Ok(Value::Str(c.to_string().into()))
                        } else {
                            Err(RtError::msg("字符串索引越界"))
                        }
                    }
                    _ => Err(RtError::msg("该值不可索引")),
                }
            }
            Expr::Try(e) => {
                let v = self.eval(env, e)?;
                match v {
                    Value::Result { ok: true, value } => Ok(*value),
                    Value::Result { ok: false, value } => Err(RtError::Propagate(*value)),
                    Value::Option { some: true, value } => Ok(*value),
                    Value::Option { some: false, .. } => {
                        Err(RtError::Propagate(Value::Option { some: false, value: Box::new(Value::Unit) }))
                    }
                    other => Ok(other),
                }
            }
            Expr::Range { start, end } => {
                let s = start.as_ref().map(|e| self.eval(env, e)).transpose()?.map(|v| int_of(&v)).unwrap_or(0);
                let en = end.as_ref().map(|e| self.eval(env, e)).transpose()?.map(|v| int_of(&v)).unwrap_or(0);
                Ok(Value::Range { start: s, end: en })
            }
            Expr::Block(b) => {
                env.push();
                let mut defers = Vec::new();
                let (cf, tail_val) = self.exec_block(env, b, &mut defers)?;
                env.pop();
                self.run_defers(env, &mut defers)?;
                match cf {
                    ControlFlow::Return(v) => Err(RtError::Return(v)),
                    _ => Ok(tail_val),
                }
            }
            Expr::If(ifexpr) => {
                let cond = self.eval(env, &ifexpr.cond)?;
                if self.truthy(&cond) {
                    env.push();
                    let mut d = Vec::new();
                    let r = self.exec_block(env, &ifexpr.then_branch, &mut d);
                    env.pop();
                    let _ = self.run_defers(env, &mut d);
                    match r {
                        Ok((ControlFlow::Return(v), _)) => Err(RtError::Return(v)),
                        Ok((_, v)) => Ok(v),
                        Err(e) => Err(e),
                    }
                } else if let Some(e2) = &ifexpr.else_branch {
                    self.eval(env, e2)
                } else {
                    Ok(Value::Unit)
                }
            }
            Expr::Match { scrutinee, arms, .. } => {
                let sv = self.eval(env, scrutinee)?;
                for arm in arms {
                    if self.pattern_matches(env, &arm.pat, &sv)? {
                        env.push();
                        let r = self.eval(env, &arm.value);
                        env.pop();
                        return r;
                    }
                }
                Err(RtError::msg("match M3 未匹配任何分支"))
            }
            Expr::Closure { params, body, .. } => Ok(Value::Closure {
                params: params.iter().map(|p| p.name.clone()).collect(),
                body: body.clone(),
                captured: env.snapshot(),
            }),
            Expr::Go { block, .. } => {
                env.push();
                let mut d = Vec::new();
                let r = self.exec_block(env, block, &mut d);
                env.pop();
                let _ = self.run_defers(env, &mut d);
                let _ = r;
                Ok(Value::Unit)
            }
            Expr::UiOp { block, .. } => {
                // SD-16 无头 UI: 声明式遍历 — Window 尾随块为子控件作用域(与发射器同构),
                // 否则闭包体内控件永不执行, @global 句柄注入失效
                env.push();
                let mut d = Vec::new();
                let r = self.ui_decl_stmts(env, &block.stmts, &mut d);
                if let Some(t) = &block.tail {
                    // 单语句块: 尾表达式即控件构造(parse_block 把末位 Expr 提升为 tail)
                    let _ = self.ui_decl_expr(env, t, &mut d)?;
                }
                env.pop();
                let _ = self.run_defers(env, &mut d);
                let _ = r;
                Ok(Value::Unit)
            }
            Expr::Paren(inner) => self.eval(env, inner),
        }
    }

    fn pattern_matches(&mut self, env: &mut Env, pat: &crate::ast::Pattern, v: &Value) -> Result<bool, RtError> {
        match pat {
            crate::ast::Pattern::Ident { name, .. } => {
                if name == "_" {
                    Ok(true)
                } else if name == "None" {
                    // builtin unit variant (Option)
                    Ok(matches!(v, Value::Option { some: false, .. }))
                } else if let Some((_, arity)) = self.variants.get(name) {
                    // unit-variant pattern: JNull (no parens) matches the
                    // variant value, NOT a variable binding
                    if *arity == 0 {
                        Ok(matches!(
                            v,
                            Value::Variant { name: vn, payload, .. }
                                if vn == name && payload.is_empty()
                        ))
                    } else {
                        Ok(false)
                    }
                } else {
                    env.define(name, v.clone());
                    Ok(true)
                }
            }
            crate::ast::Pattern::Wildcard => Ok(true),
            crate::ast::Pattern::Lit(e) => {
                let lv = self.eval(env, e)?;
                Ok(lv == *v)
            }
            crate::ast::Pattern::Path(_) => Ok(false),
            crate::ast::Pattern::Variant { name, fields } => {
                // builtin option/result variant patterns
                if name == "Some" {
                    if let Value::Option { some: true, value } = v {
                        if fields.len() == 1 {
                            return self.pattern_matches(env, &fields[0], value);
                        }
                    }
                    return Ok(false);
                }
                if name == "None" {
                    return Ok(matches!(v, Value::Option { some: false, .. }));
                }
                if name == "Ok" {
                    if let Value::Result { ok: true, value } = v {
                        if fields.len() == 1 {
                            return self.pattern_matches(env, &fields[0], value);
                        }
                    }
                    return Ok(false);
                }
                if name == "Err" {
                    if let Value::Result { ok: false, value } = v {
                        if fields.len() == 1 {
                            return self.pattern_matches(env, &fields[0], value);
                        }
                    }
                    return Ok(false);
                }
                if let Value::Variant { name: vname, payload, .. } = v {
                    if name != vname {
                        return Ok(false);
                    }
                    if fields.len() != payload.len() {
                        return Ok(false);
                    }
                    for (p, pv) in fields.iter().zip(payload.iter()) {
                        if !self.pattern_matches(env, p, pv)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                } else if let Value::Struct { ty: sty, fields: sfields } = v {
                    // 结构体模式: AEntry(k, v) — 按字段顺序绑定
                    if name != sty {
                        return Ok(false);
                    }
                    if fields.len() != sfields.len() {
                        return Ok(false);
                    }
                    for (p, (_, fv)) in fields.iter().zip(sfields.iter()) {
                        if !self.pattern_matches(env, p, fv)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
        }
    }
    // ---- binary ops ----

    fn eval_binary(&mut self, op: &crate::ast::BinOp, lhs: &Expr, rhs: &Expr, env: &mut Env) -> Result<Value, RtError> {
        use crate::ast::BinOp;
        match op {
            BinOp::And => {
                let l = self.eval(env, lhs)?;
                if !self.truthy(&l) {
                    return Ok(Value::Bool(false));
                }
                let r = self.eval(env, rhs)?;
                Ok(Value::Bool(self.truthy(&r)))
            }
            BinOp::Or => {
                let l = self.eval(env, lhs)?;
                if self.truthy(&l) {
                    return Ok(Value::Bool(true));
                }
                let r = self.eval(env, rhs)?;
                Ok(Value::Bool(self.truthy(&r)))
            }
            BinOp::Eq | BinOp::Ne => {
                let l = self.eval(env, lhs)?;
                let r = self.eval(env, rhs)?;
                let eq = l == r;
                Ok(Value::Bool(if matches!(op, BinOp::Eq) { eq } else { !eq }))
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let l = self.eval(env, lhs)?;
                let r = self.eval(env, rhs)?;
                self.compare(op, &l, &r)
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                let l = self.eval(env, lhs)?;
                let r = self.eval(env, rhs)?;
                if matches!(op, BinOp::Add) {
                    if let (Value::Str(a), Value::Str(b)) = (&l, &r) {
                        return Ok(Value::Str(format!("{}{}", a, b).into()));
                    }
                }
                self.arith_op(op, &l, &r)
            }
            BinOp::Range => {
                let l = self.eval(env, lhs)?;
                let r = self.eval(env, rhs)?;
                Ok(Value::Range { start: int_of(&l), end: int_of(&r) })
            }
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                let l = self.eval(env, lhs)?;
                let r = self.eval(env, rhs)?;
                let (a, b) = (int_of(&l), int_of(&r));
                // W41: 移位量越界 = panic; 位移按 64 位二补数环绕(与 al_wshl/wshr 对齐)
                let v = match op {
                    BinOp::BitAnd => a & b,
                    BinOp::BitOr => a | b,
                    BinOp::BitXor => a ^ b,
                    BinOp::Shl => {
                        if b < 0 || b > 63 {
                            return Err(RtError::msg(format!("移位量越界: {}", b)));
                        }
                        ((a as u64) << b) as i64
                    }
                    BinOp::Shr => {
                        if b < 0 || b > 63 {
                            return Err(RtError::msg(format!("移位量越界: {}", b)));
                        }
                        a >> b
                    }
                    _ => 0,
                };
                Ok(Value::Int(v))
            }
        }
    }

    fn arith(&mut self, op: &crate::ast::AssignOp, a: &Value, b: &Value) -> Result<Value, RtError> {
        use crate::ast::AssignOp;
        let binop = match op {
            AssignOp::AddAssign => crate::ast::BinOp::Add,
            AssignOp::SubAssign => crate::ast::BinOp::Sub,
            AssignOp::MulAssign => crate::ast::BinOp::Mul,
            AssignOp::DivAssign => crate::ast::BinOp::Div,
            AssignOp::RemAssign => crate::ast::BinOp::Rem,
            AssignOp::Assign => return Ok(b.clone()),
        };
        self.arith_op(&binop, a, b)
    }

    fn arith_op(&mut self, op: &crate::ast::BinOp, a: &Value, b: &Value) -> Result<Value, RtError> {
        use crate::ast::BinOp;
        match (a, b) {
            (Value::Int(x), Value::Int(y)) => {
                // W41/SD-1: 64 位域模运算(二补数环绕) — 与 profile 无关, 与 C 后端 al_w* 对齐
                let v = match op {
                    BinOp::Add => x.wrapping_add(*y),
                    BinOp::Sub => x.wrapping_sub(*y),
                    BinOp::Mul => x.wrapping_mul(*y),
                    BinOp::Div => {
                        if *y == 0 {
                            return Err(RtError::msg("除零错误"));
                        }
                        if *x == i64::MIN && *y == -1 {
                            return Err(RtError::msg("除法溢出: i64 最小值除以 -1"));
                        }
                        x.wrapping_div(*y)
                    }
                    BinOp::Rem => {
                        if *y == 0 {
                            return Err(RtError::msg("除零错误"));
                        }
                        if *x == i64::MIN && *y == -1 {
                            return Err(RtError::msg("取余溢出: i64 最小值对 -1"));
                        }
                        x.wrapping_rem(*y)
                    }
                    _ => return Err(RtError::msg("非法算术运算")),
                };
                Ok(Value::Int(v))
            }
            (Value::Float(_), Value::Float(_)) | (Value::Float(_), Value::Int(_)) | (Value::Int(_), Value::Float(_)) => {
                let (x, y) = (num_as_f64(a), num_as_f64(b));
                let v = match op {
                    BinOp::Add => x + y,
                    BinOp::Sub => x - y,
                    BinOp::Mul => x * y,
                    BinOp::Div => x / y,
                    BinOp::Rem => x % y,
                    _ => return Err(RtError::msg("非法算术运算")),
                };
                Ok(Value::Float(v))
            }
            _ => Err(RtError::msg("算术运算要求数值")),
        }
    }

    fn compare(&mut self, op: &crate::ast::BinOp, a: &Value, b: &Value) -> Result<Value, RtError> {
        use crate::ast::BinOp;
        if let (Value::Str(x), Value::Str(y)) = (a, b) {
            let v = match op {
                BinOp::Lt => x < y,
                BinOp::Le => x <= y,
                BinOp::Gt => x > y,
                BinOp::Ge => x >= y,
                _ => return Err(RtError::msg("非法比较")),
            };
            return Ok(Value::Bool(v));
        }
        let (x, y) = (num_as_f64(a), num_as_f64(b));
        let v = match op {
            BinOp::Lt => x < y,
            BinOp::Le => x <= y,
            BinOp::Gt => x > y,
            BinOp::Ge => x >= y,
            _ => return Err(RtError::msg("非法比较")),
        };
        Ok(Value::Bool(v))
    }

    // ---- calls ----

    /// memoized char vector for a string, keyed by Arc allocation address
    /// (O(1) index/slice on repeated access to the same string value)
    fn chars_of(&self, s: &std::sync::Arc<str>) -> std::sync::Arc<Vec<char>> {
        let key = std::sync::Arc::as_ptr(s) as *const u8 as usize;
        if let Some((stored, chars)) = self.char_cache.borrow().get(&key) {
            if std::sync::Arc::ptr_eq(stored, s) {
                return chars.clone();
            }
        }
        let v = std::sync::Arc::new(s.chars().collect::<Vec<char>>());
        self.char_cache.borrow_mut().insert(key, (s.clone(), v.clone()));
        v
    }

    fn eval_call(&mut self, env: &mut Env, callee: &Expr, args: &[crate::ast::CallArg]) -> Result<Value, RtError> {
        let mut arg_vals = Vec::new();
        for (ai, a) in args.iter().enumerate() {
            arg_vals.push(self.eval(env, &a.expr).map_err(|e| {
                RtError::msg(format!("[在调用 {} 的第 {} 个实参中] {}", match callee {
                    Expr::Ident { name, .. } => name.clone(),
                    Expr::Field { base, field, .. } => {
                        let bc = match &**base {
                            Expr::Ident { name, .. } => name.clone(),
                            _ => "?".to_string(),
                        };
                        format!("{}.{}", bc, field)
                    }
                    _ => "?".to_string(),
                }, ai + 1, crate::interp::rt_error_text(&e)))
            })?);
        }
        match callee {
            Expr::Ident { name, .. } => self.call_named_value(name, &arg_vals, env),
            Expr::Field { base, field, .. } => {
                let receiver_name = match &**base {
                    Expr::Ident { name, .. } => Some(name.clone()),
                    _ => None,
                };
                // db 内建模块（文件 JSONL 存储）——仅解释器运行（原生需 C 扩展）
                if receiver_name.as_deref() == Some("db") {
                    let r = self.call_db_method(field, &arg_vals)?;
                    return Ok(r);
                }
                // http 内建模块（std::net GET）——仅解释器运行（原生需 C 扩展）
                if receiver_name.as_deref() == Some("http") {
                    let r = self.call_http_method(field, &arg_vals)?;
                    return Ok(r);
                }
                // COW 快路径：v.push(x)/m.set(k,v) 在变量槽是缓冲区唯一持有者时原地修改
                //（O(1) 摊还）；存在别名时 get_mut 失败回退深拷贝路径——值语义不变。
                if let Expr::Ident { name, .. } = &**base {
                    if is_mutating_method(field) {
                        if let Some(r) = self.try_mutate_in_place(env, name, field, &arg_vals)? {
                            return Ok(r);
                        }
                    }
                }
                let base_val = self.eval(env, base)?;
                // W36: pop 特例 — 深拷贝回退路径中"方法返回值(元素)"与"容器新状态"必须分离;
                // 否则回退写回会把接收者变量覆盖成 Option(唯一持有路径 try_mutate 无此问题)
                if field == "pop" {
                    if let Value::Vec(items) = &base_val {
                        let mut new_items: Vec<Value> = items.iter().cloned().collect();
                        let popped = new_items.pop();
                        let ret = match popped {
                            Some(v) => Value::Option { some: true, value: Box::new(v) },
                            None => Value::Option { some: false, value: Box::new(Value::Unit) },
                        };
                        if let Some(name) = receiver_name.clone() {
                            let newv = Value::Vec(new_items.into());
                            if !env.assign(&name, newv.clone()) && self.globals.contains_key(&name) {
                                self.globals.insert(name.clone(), newv);
                            }
                        }
                        return Ok(ret);
                    }
                }
                let result = self.call_method(&base_val, field, &arg_vals)?;
                if let Some(name) = receiver_name {
                    let mutable = is_mutating_method(field)
                        && (matches!(base_val, Value::Vec(_)) || matches!(base_val, Value::Map(_)));
                    if mutable {
                        // @global 兜底: env 未命中且全局含该名 → 写全局槽
                        if !env.assign(&name, result.clone()) && self.globals.contains_key(&name) {
                            self.globals.insert(name.clone(), result.clone());
                        }
                    }
                }
                Ok(result)
            }
            Expr::Closure { .. } => {
                let c = self.eval(env, callee)?;
                self.call_closure(&c, &arg_vals)
            }
            other => {
                let c = self.eval(env, other)?;
                self.call_closure(&c, &arg_vals)
            }
        }
    }

    fn call_named_value(&mut self, name: &str, args: &[Value], env: &mut Env) -> Result<Value, RtError> {
        match name {
            "print" => {
                let text: Vec<String> = args.iter().map(|v| v.display()).collect();
                let line = text.join(" ");
                self.output.push_str(&line);
                self.output.push('\n');
                println!("{}", line);
                Ok(Value::Unit)
            }
            "now" => {
                use std::time::{SystemTime, UNIX_EPOCH};
                let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                Ok(Value::Int(secs))
            }
            // 毫秒级时钟: daemon 相位计时/性能基线用
            "now_ms" => {
                use std::time::{SystemTime, UNIX_EPOCH};
                let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
                Ok(Value::Int(ms))
            }
            // Std API (冻结, docs/STD_API_SPEC.md): 逐行读 stdin; 注入缓冲优先
            "read_line" => {
                if let Some(line) = self.input_lines.pop_front() {
                    return Ok(Value::Str(line.into()));
                }
                use std::io::BufRead;
                let mut buf = String::new();
                let n = std::io::stdin().lock().read_line(&mut buf).unwrap_or(0);
                if n == 0 {
                    return Ok(Value::Str(String::new().into()));
                }
                while buf.ends_with('\n') || buf.ends_with('\r') {
                    buf.pop();
                }
                Ok(Value::Str(buf.into()))
            }
            "env" => {
                let name = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Str(std::env::var(&name).unwrap_or_default().into()))
            }
            // 目录条目列表(仅名字, 不含子目录路径): file_list(dir) -> Vec<String>
            "file_list" => {
                let dir = args.first().map(|v| v.display()).unwrap_or_default();
                let mut out: Vec<Value> = Vec::new();
                match std::fs::read_dir(&dir) {
                    Ok(rd) => {
                        let mut names: Vec<String> = rd
                            .filter_map(|e| e.ok())
                            .map(|e| e.file_name().to_string_lossy().to_string())
                            .collect();
                        names.sort();
                        for n in names {
                            out.push(Value::Str(n.into()));
                        }
                    }
                    Err(_) => {}
                }
                Ok(Value::Vec(std::sync::Arc::new(out)))
            }
            "exit" => {
                let code = match args.first() {
                    Some(Value::Int(i)) => *i,
                    Some(Value::Float(f)) => *f as i64,
                    Some(Value::Bool(b)) => *b as i64,
                    _ => 0,
                };
                Err(RtError::Exit(code))
            }
            "sleep" => {
                let ms = match args.first() {
                    Some(Value::Int(i)) => *i,
                    _ => 0,
                };
                std::thread::sleep(std::time::Duration::from_millis(ms.max(0) as u64));
                Ok(Value::Unit)
            }
            // SD-16: UI 原语内建 — 解释执行为无头同构模型(编译产物=真窗口; AINE_UI_HEADLESS=1 同无头)
            "get_text" => {
                let h = match args.first() { Some(Value::Int(i)) => *i, _ => 0 };
                Ok(Value::Str(self.ui_texts.get(&h).cloned().unwrap_or_default().into()))
            }
            "set_text" => {
                let h = match args.first() { Some(Value::Int(i)) => *i, _ => 0 };
                let s = args.get(1).map(|v| v.display()).unwrap_or_default();
                if h > 0 { self.ui_texts.insert(h, s); }
                Ok(Value::Unit)
            }
            "listbox_add" => {
                let h = match args.first() { Some(Value::Int(i)) => *i, _ => 0 };
                let s = args.get(1).map(|v| v.display()).unwrap_or_default();
                if h > 0 { self.ui_lists.entry(h).or_insert_with(|| (Vec::new(), -1)).0.push(s); }
                Ok(Value::Unit)
            }
            "listbox_clear" => {
                let h = match args.first() { Some(Value::Int(i)) => *i, _ => 0 };
                if h > 0 {
                    if let Some(e) = self.ui_lists.get_mut(&h) { e.0.clear(); e.1 = -1; }
                }
                Ok(Value::Unit)
            }
            "listbox_selected" => {
                let h = match args.first() { Some(Value::Int(i)) => *i, _ => 0 };
                Ok(Value::Int(self.ui_lists.get(&h).map(|e| e.1 as i64).unwrap_or(-1)))
            }
            "window_new" | "label_new" | "button_new" | "input_new" | "listbox_new" => {
                self.ui_handles += 1;
                Ok(Value::Int(self.ui_handles))
            }
            "button_onclick" | "ui_run" => Ok(Value::Unit),
            "json_encode" => {
                let v = args.first().cloned().unwrap_or(Value::Unit);
                match crate::json::encode(&v) {
                    Ok(s) => Ok(Value::Str(s.into())),
                    Err(e) => Err(RtError::msg(e)),
                }
            }
            "json_decode" => {
                let s = args.first().map(|v| v.display()).unwrap_or_default();
                match crate::json::decode(&s) {
                    Ok(v) => Ok(v),
                    Err(e) => Err(RtError::msg(e)),
                }
            }
            // http_request(method, url, headers: Map, body, on_chunk) -> i32
            // 逐行回调 on_chunk(闭包或函数名); 错误返回 0
            "http_request" => {
                let method = args.first().map(|v| v.display()).unwrap_or_default();
                let url = args.get(1).map(|v| v.display()).unwrap_or_default();
                let mut headers: Vec<(String, String)> = Vec::new();
                if let Some(Value::Map(entries)) = args.get(2) {
                    for (k, v) in entries {
                        headers.push((k.clone(), v.display()));
                    }
                }
                let body = args.get(3).map(|v| v.display()).unwrap_or_default();
                let cb = args.get(4).cloned();
                let mut resp = match crate::http::open(&method, &url, &headers, &body) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("{}", e);
                        return Ok(Value::Int(0));
                    }
                };
                let status = resp.status;
                use std::io::BufRead;
                loop {
                    let mut line = String::new();
                    let n = match resp.reader.read_line(&mut line) {
                        Ok(n) => n,
                        Err(_) => break,
                    };
                    if n == 0 {
                        break;
                    }
                    while line.ends_with('\n') || line.ends_with('\r') {
                        line.pop();
                    }
                    if let Some(c) = &cb {
                        let arg = Value::Str(line.clone().into());
                        match c {
                            Value::Closure { .. } => {
                                if let Err(e) = self.call_closure(c, &[arg]) {
                                    eprintln!("{}", crate::interp::rt_error_text(&e));
                                    break;
                                }
                            }
                            Value::Str(fname) => {
                                if let Some(f) = self.fns.get(&**fname).cloned() {
                                    if let Err(e) = self.call_fn(&f, &[arg]) {
                                        eprintln!("{}", crate::interp::rt_error_text(&e));
                                        break;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Ok(Value::Int(status as i64))
            }
            // 断言内建：失败即 panic（确定性、不可捕获），与索引越界同一资格模型
            "assert" => {
                let cond_ok = match args.first() {
                    Some(Value::Bool(b)) => *b,
                    Some(other) => {
                        return Err(RtError::msg(format!(
                            "assert 第一个参数必须是 bool，实际是 {}（于函数 {}）",
                            other.display(),
                            self.fn_context()
                        )))
                    }
                    None => {
                        return Err(RtError::msg("assert 需要参数：assert(cond) 或 assert(cond, msg)"))
                    }
                };
                if cond_ok {
                    Ok(Value::Unit)
                } else {
                    let msg = args
                        .get(1)
                        .map(|v| v.display())
                        .unwrap_or_else(|| "条件为假".to_string());
                    Err(RtError::msg(format!("断言失败: {} （于函数 {}）", msg, self.fn_context())))
                }
            }
            "read_file" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                // 重试：Windows 杀软/索引器瞬时锁可致偶发读取失败
                let mut result: Option<Result<String, std::io::Error>> = None;
                for attempt in 0..5 {
                    match std::fs::read_to_string(&path) {
                        Ok(s) => {
                            result = Some(Ok(s));
                            break;
                        }
                        Err(e) => {
                            result = Some(Err(e));
                            if attempt < 4 {
                                std::thread::sleep(std::time::Duration::from_millis(50 * (attempt + 1)));
                            }
                        }
                    }
                }
                match result.unwrap() {
                    Ok(s) => Ok(Value::Str(s.into())),
                    Err(e) => Ok(Value::Str(format!("[read_file error: {}]", e).into())),
                }
            }
            // std/io 内建（M6-STD-2）：真实文件写入
            "write_file" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                let content = args.get(1).map(|v| v.display()).unwrap_or_default();
                match std::fs::write(&path, content) {
                    Ok(_) => Ok(Value::Bool(true)),
                    Err(_) => Ok(Value::Bool(false)),
                }
            }
            "append_file" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                let content = args.get(1).map(|v| v.display()).unwrap_or_default();
                use std::io::Write;
                match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                    Ok(mut f) => match f.write_all(content.as_bytes()) {
                        Ok(_) => Ok(Value::Bool(true)),
                        Err(_) => Ok(Value::Bool(false)),
                    },
                    Err(_) => Ok(Value::Bool(false)),
                }
            }
            "file_exists" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Bool(std::path::Path::new(&path).exists()))
            }
            // 不覆盖改名: 目标已存在即失败(Windows = MoveFileExW + MOVEFILE_FAIL_IF_EXISTS,
            // 原子判定; 检查+改名两步有空窗, 不能用来实现"绝不覆盖")
            "file_rename_noreplace" => {
                let from = args.first().map(|v| v.display()).unwrap_or_default();
                let to = args.get(1).map(|v| v.display()).unwrap_or_default();
                Ok(Value::Bool(rename_noreplace(&from, &to)))
            }
            "file_rename" => {
                let from = args.first().map(|v| v.display()).unwrap_or_default();
                let to = args.get(1).map(|v| v.display()).unwrap_or_default();
                Ok(Value::Bool(std::fs::rename(&from, &to).is_ok()))
            }
            "proc_run" => {
                // proc_run(prog, args, stdin_text[, opts]) -> Map{exit, stdout[, stderr][, timedout]}
                // opts: {hide: bool   无窗口(CREATE_NO_WINDOW)
                //        stderr: bool 捕获 stderr → 结果多一个 stderr 键
                //        timeout_ms: int 超时即 kill, exit = -124, timedout = true}
                let prog = args.first().map(|v| v.display()).unwrap_or_default();
                let mut cmd_args: Vec<String> = Vec::new();
                if let Some(Value::Vec(v)) = args.get(1) {
                    for a in v.iter() {
                        cmd_args.push(a.display());
                    }
                }
                let stdin_text = args.get(2).map(|v| v.display()).unwrap_or_default();
                let (hide, cap_err, timeout_ms) = match args.get(3) {
                    Some(Value::Map(kv)) => {
                        let get = |k: &str| kv.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
                        let hide = matches!(get("hide"), Some(Value::Bool(true)));
                        let cap = matches!(get("stderr"), Some(Value::Bool(true)));
                        let tmo = match get("timeout_ms") {
                            Some(Value::Int(n)) if n > 0 => Some(n),
                            _ => None,
                        };
                        (hide, cap, tmo)
                    }
                    _ => (false, false, None),
                };
                Ok(run_child(&prog, &cmd_args, &stdin_text, hide, cap_err, timeout_ms))
            }
            "file_ctime" => {
                // 创建时间(UNIX 秒); 缺失 -1
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Int(file_time_secs(&path, TimeKind::Created)))
            }
            "file_atime" => {
                // 最后访问时间(UNIX 秒); 缺失 -1
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Int(file_time_secs(&path, TimeKind::Accessed)))
            }
            "is_symlink" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Bool(std::fs::symlink_metadata(&path).map(|m| m.file_type().is_symlink()).unwrap_or(false)))
            }
            "file_attr_bits" => {
                // Windows FILE_ATTRIBUTE_* 原始位(只读/隐藏/系统/目录…); 不可用 -1
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Int(file_attr_bits(&path)))
            }
            "localtime" => {
                // localtime(secs) -> Map{year,month,day,hour,minute,second,wday}
                let secs = match args.first() {
                    Some(Value::Int(i)) => *i,
                    Some(Value::Float(f)) => *f as i64,
                    _ => 0,
                };
                let kv: Vec<(String, Value)> = localtime_fields(secs)
                    .into_iter()
                    .map(|(k, v)| (k, Value::Int(v)))
                    .collect();
                Ok(Value::Map(kv))
            }
            "hash_hex" => {
                // hash_hex(algo, text) -> 小写十六进制; algo ∈ {md5, sha1, sha256}
                let algo = args.first().map(|v| v.display()).unwrap_or_default();
                let text = args.get(1).map(|v| v.display()).unwrap_or_default();
                Ok(Value::Str(crate::hash_prelude::hash_hex(&algo, text.as_bytes()).into()))
            }
            "hash_bytes_hex" => {
                // hash_bytes_hex(algo, Vec<i64>) -> 小写十六进制(文件内容哈希用)
                let algo = args.first().map(|v| v.display()).unwrap_or_default();
                let mut bytes: Vec<u8> = Vec::new();
                if let Some(Value::Vec(v)) = args.get(1) {
                    for x in v.iter() {
                        if let Value::Int(i) = x { bytes.push((*i as i64 & 0xff) as u8); }
                    }
                }
                Ok(Value::Str(crate::hash_prelude::hash_hex(&algo, &bytes).into()))
            }
            "dir_create" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Bool(std::fs::create_dir_all(&path).is_ok()))
            }
            "file_delete" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Bool(std::fs::remove_file(&path).is_ok()))
            }
            "file_size" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Int(match std::fs::metadata(&path) {
                    Ok(m) => m.len() as i64,
                    Err(_) => -1,
                }))
            }
            "file_mtime" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Int(
                    match std::fs::metadata(&path).and_then(|m| m.modified()) {
                        Ok(t) => t
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or(-1),
                        Err(_) => -1,
                    },
                ))
            }
            "is_dir" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                Ok(Value::Bool(std::path::Path::new(&path).is_dir()))
            }
            "read_bytes" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                // 可选第 2 参: 最多读取的字节数(撤销校验按内容哈希时避免整读大文件)
                let max_len = match args.get(1) {
                    Some(Value::Int(n)) if *n >= 0 => Some(*n as usize),
                    _ => None,
                };
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        let take = max_len.map(|m| m.min(bytes.len())).unwrap_or(bytes.len());
                        let items: Vec<Value> = bytes[..take].iter().map(|b| Value::Int(*b as i64)).collect();
                        Ok(Value::Vec(items.into()))
                    }
                    Err(e) => Ok(Value::Str(format!("[read_bytes error: {}]", e).into())),
                }
            }
            "write_bytes" => {
                let path = args.first().map(|v| v.display()).unwrap_or_default();
                // 接受 Vec<Int>（0-255）写原始字节
                let data = args.get(1).and_then(|v| {
                    if let Value::Vec(arc) = v {
                        let mut bytes = Vec::new();
                        for item in arc.iter() {
                            if let Value::Int(i) = item {
                                bytes.push(*i as u8);
                            }
                        }
                        Some(bytes)
                    } else { None }
                });
                match data {
                    Some(bytes) => match std::fs::write(&path, &bytes) {
                        Ok(_) => Ok(Value::Bool(true)),
                        Err(_) => Ok(Value::Bool(false)),
                    },
                    None => Ok(Value::Bool(false)),
                }
            }
            // base64 编解码（传二进制到 AI 接口用）
            "base64_encode" => {
                let data = args.first().and_then(|v| {
                    if let Value::Vec(arc) = v {
                        let mut bytes = Vec::new();
                        for item in arc.iter() {
                            if let Value::Int(i) = item { bytes.push(*i as u8); }
                        }
                        Some(bytes)
                    } else if let Value::Str(st) = v {
                        Some(st.as_bytes().to_vec())
                    } else { None }
                });
                match data {
                    Some(bytes) => {
                        const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
                        let mut out = String::new();
                        for chunk in bytes.chunks(3) {
                            let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
                            out.push(CHARS[(b[0] >> 2) as usize] as char);
                            out.push(CHARS[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
                            out.push(if chunk.len() > 1 { CHARS[(((b[1] & 0x0F) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
                            out.push(if chunk.len() > 2 { CHARS[(b[2] & 0x3F) as usize] as char } else { '=' });
                        }
                        Ok(Value::Str(out.into()))
                    }
                    None => Ok(Value::Str("".into())),
                }
            }
            "base64_decode" => {
                let input = args.first().map(|v| v.display()).unwrap_or_default();
                const REV: fn(u8) -> Option<u8> = |c| match c {
                    b'A'..=b'Z' => Some(c - b'A'),
                    b'a'..=b'z' => Some(c - b'a' + 26),
                    b'0'..=b'9' => Some(c - b'0' + 52),
                    b'+' => Some(62),
                    b'/' => Some(63),
                    _ => None,
                };
                let bytes: Vec<u8> = input.bytes().filter(|c| *c != b'=' && *c != b'\n' && *c != b'\r').collect();
                let mut out = Vec::new();
                for chunk in bytes.chunks(4) {
                    let b = [REV(chunk[0]).unwrap_or(0), REV(*chunk.get(1).unwrap_or(&b'A')).unwrap_or(0),
                             REV(*chunk.get(2).unwrap_or(&b'A')).unwrap_or(0), REV(*chunk.get(3).unwrap_or(&b'A')).unwrap_or(0)];
                    out.push((b[0] << 2) | (b[1] >> 4));
                    if chunk.len() > 2 { out.push((b[1] << 4) | (b[2] >> 2)); }
                    if chunk.len() > 3 { out.push((b[2] << 6) | b[3]); }
                }
                let items: Vec<Value> = out.iter().map(|b| Value::Int(*b as i64)).collect();
                Ok(Value::Vec(items.into()))
            }
            "to_bytes" => {
                // 字符串 → UTF-8 字节 Vec<Int>
                let text = args.first().map(|v| v.display()).unwrap_or_default();
                let items: Vec<Value> = text.bytes().map(|b| Value::Int(b as i64)).collect();
                Ok(Value::Vec(items.into()))
            }
            "bytes_to_string" => {
                // 字节 Vec<Int> → 字符串
                let data = args.first().and_then(|v| {
                    if let Value::Vec(arc) = v {
                        let mut bytes = Vec::new();
                        for item in arc.iter() {
                            if let Value::Int(i) = item { bytes.push(*i as u8); }
                        }
                        Some(bytes)
                    } else { None }
                });
                match data {
                    Some(bytes) => match String::from_utf8(bytes) {
                        Ok(s) => Ok(Value::Str(s.into())),
                        Err(e) => Ok(Value::Str(format!("[bytes_to_string error: {}]", e).into())),
                    },
                    None => Ok(Value::Str("[bytes_to_string error: 需要 Vec<Int> 字节参数]".into())),
                }
            }
            // Vec.concat: 追加在 Vec 方法区
            // 值语义内建（B5-M29）：move/clone 的解释器侧
            //（interp Vec 为持久化结构，clone 即共享引用，语义与 C 深拷贝一致）
            "al_vec_clone" => {
                match args.first() {
                    Some(Value::Vec(items)) => Ok(Value::Vec(items.clone())),
                    _ => Ok(Value::Vec(Vec::new().into())),
                }
            }
            "al_zero_vec" => Ok(Value::Vec(Vec::new().into())),
            "al_zero_map" => Ok(Value::Map(Vec::new())),
            "al_map_clone" => {
                match args.first() {
                    Some(Value::Map(entries)) => Ok(Value::Map(entries.clone())),
                    _ => Ok(Value::Map(Vec::new())),
                }
            }
            "al_strdup_lit" => {
                match args.first() {
                    Some(v @ Value::Str(_)) => Ok(v.clone()),
                    other => Ok(other.cloned().unwrap_or(Value::Str("".into()))),
                }
            }
            "al_strcat_own" => {
                let text: Vec<String> = args.iter().map(|v| v.display()).collect();
                Ok(Value::Str(text.join("").into()))
            }
            "run_ui" => {
                let comp = args.first().map(|v| v.display()).unwrap_or_default();
                let rendered = self.render_component(&comp);
                let line = format!("[ui] 组件 {} 渲染:\n{}", comp, rendered);
                self.output.push_str(&line);
                println!("{}", line);
                Ok(Value::Unit)
            }
            "Ok" => {
                let v = args.first().cloned().unwrap_or(Value::Unit);
                Ok(Value::Result { ok: true, value: Box::new(v) })
            }
            "Err" => {
                let v = args.first().cloned().unwrap_or(Value::Str(String::new().into()));
                Ok(Value::Result { ok: false, value: Box::new(v) })
            }
            "Some" => {
                let v = args.first().cloned().unwrap_or(Value::Unit);
                Ok(Value::Option { some: true, value: Box::new(v) })
            }
            "None" => Ok(Value::Option { some: false, value: Box::new(Value::Unit) }),
            // SD-16 无头: 控件调用分配句柄; Input 第二参 / List 第一参为具名 @global 时注入句柄
            "Window" | "Text" | "Input" | "Button" | "List" | "Panel" | "Row" | "Column"
            | "TextInput" | "ListItem" | "Dialog" | "Image" => {
                self.ui_handles += 1;
                let h = self.ui_handles;
                let bind: Option<String> = match name {
                    "Input" => match args.get(1) { Some(Value::Str(s)) => Some(s.to_string()), _ => None },
                    "List" => match args.first() { Some(Value::Str(s)) => Some(s.to_string()), _ => None },
                    _ => None,
                };
                if let Some(g) = bind {
                    if self.globals.contains_key(&g) {
                        self.globals.insert(g, Value::Int(h));
                    }
                }
                if name == "Text" {
                    if let Some(t) = args.first() {
                        self.ui_texts.insert(h, t.display());
                    }
                }
                Ok(Value::Int(h))
            }
            "db" => Ok(Value::Nil),
            _ => {
                if let Some((ty, arity)) = self.variants.get(name).cloned() {
                    if args.len() == arity {
                        return Ok(Value::Variant { ty, name: name.to_string(), payload: args.to_vec() });
                    }
                }
                if let Some(f) = self.fns.get(name).cloned() {
                    self.call_fn(&f, args)
                } else if let Some(v) = env.get(name) {
                    self.call_closure(&v, args)
                } else if let Some(v) = self.globals.get(name).cloned() {
                    self.call_closure(&v, args)
                } else {
                    Err(RtError::msg(format!("未定义的函数 '{}'", name)))
                }
            }
        }
    }

    /// 可变方法调用（push/pop/clear/sort/set/remove）的原地快路径：
    /// 当变量槽是缓冲区的唯一持有者时直接修改（O(1) 摊还），否则返回 None 回退
    /// 深拷贝路径。值语义不变：任何别名绑定都会使 strong_count > 1 而走回退。
    fn try_mutate_in_place(&mut self, env: &mut Env, name: &str, method: &str, args: &[Value]) -> Result<Option<Value>, RtError> {
        // @global 槽兜底(与 Expr::Assign 的 globals 写回同族): 函数内 g.set(k,v)/g.push(x)
        let slot = match env.frames.iter_mut().rev().find_map(|f| f.get_mut(name)) {
            Some(s) => s,
            None => match self.globals.get_mut(name) {
                Some(s) => s,
                None => return Ok(None),
            },
        };
        match slot {
            Value::Vec(arc) => {
                let Some(items) = std::sync::Arc::get_mut(arc) else {
                    return Ok(None);
                };
                match method {
                    "push" => {
                        items.push(args.first().cloned().unwrap_or(Value::Unit));
                        Ok(Some(slot.clone()))
                    }
                    // SD-9: pop 返回 Option (原地缩容保留, 空容器 None)
                    "pop" => Ok(Some(match items.pop() {
                        Some(v) => Value::Option { some: true, value: Box::new(v) },
                        None => Value::Option { some: false, value: Box::new(Value::Unit) },
                    })),
                    "clear" => {
                        items.clear();
                        Ok(Some(Value::Unit))
                    }
                    "sort" => {
                        items.sort_by(value_order_cmp);
                        Ok(Some(Value::Unit))
                    }
                    "set" => {
                        if let (Some(Value::Int(idx)), Some(v)) = (args.first(), args.get(1)) {
                            // W35/W37: 越界 = panic(SD-5 第 1 项); 负索引同样越界
                            if *idx < 0 || (*idx as usize) >= items.len() {
                                return Err(RtError::msg(format!("索引越界: idx={} len={}", idx, items.len())));
                            }
                            items[*idx as usize] = v.clone();
                        }
                        Ok(Some(slot.clone()))
                    }
                    "remove" => {
                        if let Some(Value::Int(idx)) = args.first() {
                            if *idx < 0 || (*idx as usize) >= items.len() {
                                return Err(RtError::msg(format!("索引越界: idx={} len={}", idx, items.len())));
                            }
                            items.remove(*idx as usize);
                        }
                        Ok(Some(slot.clone()))
                    }
                    "insert" => {
                        if let (Some(Value::Int(idx)), Some(v)) = (args.first(), args.get(1)) {
                            // W37: 负索引钳制到 0(与 C 后端 al_vec_insert 对齐; 规范 §14.1 越界钳制)
                            let pos = if *idx < 0 { 0usize } else { (*idx as usize).min(items.len()) };
                            items.insert(pos, v.clone());
                        }
                        Ok(Some(slot.clone()))
                    }
                    _ => Ok(None),
                }
            }
            Value::Map(entries) => match method {
                "set" => {
                    if let (Some(Value::Str(k)), Some(v)) = (args.first(), args.get(1)) {
                        let kstr = k.to_string();
                        if let Some(slot) = entries.iter_mut().find(|(ek, _)| *ek == kstr) {
                            slot.1 = v.clone();
                        } else {
                            entries.push((k.to_string(), v.clone()));
                        }
                    }
                    Ok(Some(Value::Unit))
                }
                "remove" => {
                    if let Some(Value::Str(k)) = args.first() {
                        let kref = k.as_ref();
                        entries.retain(|(ek, _)| ek.as_str() != kref);
                    }
                    Ok(Some(Value::Unit))
                }
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    fn call_method(&mut self, base: &Value, method: &str, args: &[Value]) -> Result<Value, RtError> {
        match base {
            Value::Str(s) => match method {
                "clone" => Ok(Value::Str(s.clone())),
                "len" => Ok(Value::Int(s.chars().count() as i64)),
                // 第 i 个字符的码点(0 基,按字符计): 宽度表整数二分等热点用
                "codepoint_at" => {
                    let i = args.first().and_then(|v| match v { Value::Int(n) => Some(*n as usize), _ => None }).unwrap_or(0);
                    match s.chars().nth(i) {
                        Some(c) => Ok(Value::Int(c as i64)),
                        None => Ok(Value::Int(-1)),
                    }
                }
                "to_f64" => match s.trim().parse::<f64>() {
                    Ok(f) => Ok(Value::Float(f)),
                    Err(_) => Err(RtError::msg(format!("无法解析为数值: '{}'", s))),
                },
                "to_i32" => match s.trim().parse::<i64>() {
                    Ok(i) => Ok(Value::Int(i)),
                    Err(_) => Err(RtError::msg(format!("无法解析为整数: '{}'", s))),
                },
                "starts_with" => {
                    let p = args.first().and_then(|v| match v { Value::Str(x) => Some(x.clone()), _ => None }).unwrap_or_else(|| "".into());
                    Ok(Value::Bool(s.starts_with(&*p)))
                }
                "contains" => {
                    let p = args.first().and_then(|v| match v { Value::Str(x) => Some(x.clone()), _ => None }).unwrap_or_else(|| "".into());
                    Ok(Value::Bool(s.contains(&*p)))
                }
                "ends_with" => {
                    let p = args.first().and_then(|v| match v { Value::Str(x) => Some(x.clone()), _ => None }).unwrap_or_else(|| "".into());
                    Ok(Value::Bool(s.ends_with(&*p)))
                }
                "trim" => Ok(Value::Str(s.trim().into())),
                "split" => {
                    let sep = args.first().and_then(|v| match v { Value::Str(x) => Some(x.clone()), _ => None }).unwrap_or_else(|| ",".into());
                    let parts: Vec<Value> = if sep.is_empty() {
                        s.chars().map(|c| Value::Str(c.to_string().into())).collect()
                    } else {
                        s.split(&*sep).map(|p| Value::Str(p.into())).collect()
                    };
                    Ok(Value::Vec(parts.into()))
                }
                "replace" => {
                    let from = args.first().and_then(|v| match v { Value::Str(x) => Some(x.clone()), _ => None }).unwrap_or_else(|| "".into());
                    let to = args.get(1).and_then(|v| match v { Value::Str(x) => Some(x.clone()), _ => None }).unwrap_or_else(|| "".into());
                    Ok(Value::Str(s.replace(&*from, &*to).into()))
                }
                _ => Ok(Value::Nil),
            },
            Value::Vec(items) => match method {
                "len" => Ok(Value::Int(items.len() as i64)),
                "push" => {
                    let mut new_items: Vec<Value> = items.iter().cloned().collect();
                    if let Some(v) = args.first() {
                        new_items.push(v.clone());
                    }
                    Ok(Value::Vec(new_items.into()))
                }
                "iter" => Ok(Value::Vec(items.clone())),
                "concat" => {
                    // O(n) 一次分配拼接
                    let mut new_items: Vec<Value> = items.iter().cloned().collect();
                    if let Some(Value::Vec(other)) = args.first() {
                        for item in other.iter() {
                            new_items.push(item.clone());
                        }
                    }
                    Ok(Value::Vec(new_items.into()))
                }
                "map" => {
                    let mut out = Vec::new();
                    for item in items.iter() {
                        if let Some(f) = args.first() {
                            out.push(self.call_closure(f, &[item.clone()])?);
                        }
                    }
                    Ok(Value::Vec(out.into()))
                }
                "sum" => {
                    let mut total = 0.0;
                    let mut is_float = false;
                    for item in items.iter() {
                        match item {
                            Value::Int(i) => total += *i as f64,
                            Value::Float(f) => {
                                total += *f;
                                is_float = true;
                            }
                            _ => {}
                        }
                    }
                    if is_float {
                        Ok(Value::Float(total))
                    } else {
                        Ok(Value::Int(total as i64))
                    }
                }
                "get" => {
                    // SD-9 缺失值模型: Vec.get 界内 Some(elem), 越界 None (与 Map.get 一致)
                    let i = args.first().map(int_of).unwrap_or(0) as usize;
                    match items.get(i).cloned() {
                        Some(v) => Ok(Value::Option { some: true, value: Box::new(v) }),
                        None => Ok(Value::Option { some: false, value: Box::new(Value::Unit) }),
                    }
                }
                "pop" => {
                    // SD-9: Vec.pop 界内 Some(尾元素), 空 None
                    let mut new_items: Vec<Value> = items.iter().cloned().collect();
                    match new_items.pop() {
                        Some(v) => Ok(Value::Option { some: true, value: Box::new(v) }),
                        None => Ok(Value::Option { some: false, value: Box::new(Value::Unit) }),
                    }
                }
                "clear" => Ok(Value::Vec(Vec::new().into())),
                "sort" => {
                    let mut new_items: Vec<Value> = items.iter().cloned().collect();
                    new_items.sort_by(value_order_cmp);
                    Ok(Value::Vec(new_items.into()))
                }
                "set" => {
                    let mut new_items: Vec<Value> = items.iter().cloned().collect();
                    if let (Some(Value::Int(idx)), Some(v)) = (args.first(), args.get(1)) {
                        // W35/W37: 越界 = panic(SD-5 第 1 项)
                        if *idx < 0 || (*idx as usize) >= new_items.len() {
                            return Err(RtError::msg(format!("索引越界: idx={} len={}", idx, new_items.len())));
                        }
                        new_items[*idx as usize] = v.clone();
                    }
                    Ok(Value::Vec(new_items.into()))
                }
                "remove" => {
                    let mut new_items: Vec<Value> = items.iter().cloned().collect();
                    if let Some(Value::Int(idx)) = args.first() {
                        if *idx < 0 || (*idx as usize) >= new_items.len() {
                            return Err(RtError::msg(format!("索引越界: idx={} len={}", idx, new_items.len())));
                        }
                        new_items.remove(*idx as usize);
                    }
                    Ok(Value::Vec(new_items.into()))
                }
                "insert" => {
                    let mut new_items: Vec<Value> = items.iter().cloned().collect();
                    if let (Some(Value::Int(idx)), Some(v)) = (args.first(), args.get(1)) {
                        // W37: 负索引钳制到 0(与 C 后端 al_vec_insert 对齐)
                        let pos = if *idx < 0 { 0usize } else { (*idx as usize).min(new_items.len()) };
                        new_items.insert(pos, v.clone());
                    }
                    Ok(Value::Vec(new_items.into()))
                }
                _ => Ok(Value::Nil),
            },
            Value::Map(entries) => match method {
                "set" => {
                    let mut new_entries = entries.clone();
                    if let (Some(Value::Str(k)), Some(v)) = (args.first(), args.get(1)) {
                        let kstr = k.to_string();
                        if let Some(slot) = new_entries.iter_mut().find(|(ek, _)| *ek == kstr) {
                            slot.1 = v.clone();
                        } else {
                            new_entries.push((k.to_string(), v.clone()));
                        }
                    }
                    Ok(Value::Map(new_entries))
                }
                "get" => {
                    let k = args.first().and_then(|v| match v { Value::Str(x) => Some(x.clone()), _ => None });
                    let v = k.and_then(|k| entries.iter().find(|(ek, _)| ek.as_str() == &*k).map(|(_, v)| v.clone()));
                    match v {
                        Some(v) => Ok(Value::Option { some: true, value: Box::new(v) }),
                        None => Ok(Value::Option { some: false, value: Box::new(Value::Unit) }),
                    }
                }
                "contains" => {
                    let k = args.first().and_then(|v| match v { Value::Str(x) => Some(x.clone()), _ => None });
                    Ok(Value::Bool(k.map(|k| entries.iter().any(|(ek, _)| ek.as_str() == &*k)).unwrap_or(false)))
                }
                "len" => Ok(Value::Int(entries.len() as i64)),
                "keys" => {
                    let v: Vec<Value> = entries.iter().map(|(k, _)| Value::Str(k.clone().into())).collect();
                    Ok(Value::Vec(v.into()))
                }
                "remove" => {
                    let k = args.first().and_then(|v| match v { Value::Str(x) => Some(x.clone()), _ => None });
                    let new_entries: Vec<(String, Value)> = entries
                        .iter()
                        .filter(|(ek, _)| k.as_deref().map(|k| ek.as_str() != k).unwrap_or(true))
                        .cloned()
                        .collect();
                    Ok(Value::Map(new_entries))
                }
                "values" => {
                    let v: Vec<Value> = entries.iter().map(|(_, v)| v.clone()).collect();
                    Ok(Value::Vec(v.into()))
                }
                _ => Ok(Value::Nil),
            },
            Value::MapType => match method {
                "new" => Ok(Value::Map(Vec::new())),
                _ => Ok(Value::Nil),
            },
            Value::Option { some, value } => match method {
                "unwrap_or" => {
                    let default = args.first().cloned().unwrap_or(Value::Unit);
                    Ok(if *some { *value.clone() } else { default })
                }
                "unwrap" => {
                    if *some {
                        Ok(*value.clone())
                    } else {
                        Err(RtError::Propagate(Value::Option { some: false, value: Box::new(Value::Unit) }))
                    }
                }
                "is_some" => Ok(Value::Bool(*some)),
                _ => Ok(Value::Nil),
            },
            Value::Result { ok, value } => match method {
                "unwrap_or" => {
                    let default = args.first().cloned().unwrap_or(Value::Unit);
                    Ok(if *ok { *value.clone() } else { default })
                }
                "unwrap" => {
                    if *ok {
                        Ok(*value.clone())
                    } else {
                        Err(RtError::Propagate(*value.clone()))
                    }
                }
                _ => Ok(Value::Nil),
            },
            Value::Struct { ty, .. } => {
                // user impl method: self bound as first param
                if let Some(methods) = self.impls.get(ty).cloned() {
                    if let Some(f) = methods.into_iter().find(|f| f.sig.name == method) {
                        let mut call_args = Vec::with_capacity(args.len() + 1);
                        call_args.push(base.clone());
                        call_args.extend_from_slice(args);
                        return self.call_fn(&f, &call_args);
                    }
                }
                Ok(Value::Nil)
            }
            Value::Nil => match method {
                "init" | "insert" | "delete" => Ok(Value::Unit),
                "query" => Ok(Value::Vec(Vec::new().into())),
                _ => Ok(Value::Nil),
            },
            _ => Ok(Value::Nil),
        }
    }

    // ---- f-string interpolation ----

    fn eval_fmt(&mut self, env: &mut Env, s: &str) -> Result<Value, RtError> {
        let mut out = String::new();
        let mut rest = s;
        while let Some(start) = rest.find('{') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            match crate::parser::fmt_brace_end(after) {
                Some(end) => {
                    let expr_src = &after[..end];
                    if let Some(expr) = crate::parser::parse_expression_str(expr_src) {
                        let v = self.eval(env, &expr)?;
                        out.push_str(&v.display());
                    } else {
                        out.push_str(&format!("{{{}}}", expr_src));
                    }
                    rest = &after[end + 1..];
                }
                None => {
                    out.push_str(&rest[start..]);
                    break;
                }
            }
        }
        out.push_str(rest);
        Ok(Value::Str(out.into()))
    }
}

/// Public text of a runtime error (for the CLI).
/// 不覆盖改名(跨平台): Windows 用 MoveFileExW + MOVEFILE_FAIL_IF_EXISTS 原子判定;
/// 其余平台退化为 hard_link + remove(同卷文件; 目标已存在即失败)。
#[cfg(windows)]
fn rename_noreplace(from: &str, to: &str) -> bool {
    use std::os::windows::ffi::OsStrExt;
    extern "system" {
        fn MoveFileExW(existing: *const u16, new_name: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_FAIL_IF_EXISTS: u32 = 0x40;
    let a: Vec<u16> = std::ffi::OsStr::new(from).encode_wide().chain(std::iter::once(0)).collect();
    let b: Vec<u16> = std::ffi::OsStr::new(to).encode_wide().chain(std::iter::once(0)).collect();
    unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_FAIL_IF_EXISTS) != 0 }
}

#[cfg(not(windows))]
fn rename_noreplace(from: &str, to: &str) -> bool {
    if std::path::Path::new(to).exists() {
        return false;
    }
    if std::fs::hard_link(from, to).is_ok() {
        std::fs::remove_file(from).is_ok()
    } else {
        false
    }
}

/// SD-20 sort 序: 数值按值序(Int/Float 混比按 f64), 字符串按字符序, 其余按显示文本。
/// 此前一律 display 比较 → [10,9,2,100,1] 排成 [1,10,100,2,9](数值序错, 差分抓不到因为两路一致)。
fn value_order_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Value::Int(x), Value::Float(y)) => (*x as f64).partial_cmp(y).unwrap_or(Ordering::Equal),
        (Value::Float(x), Value::Int(y)) => x.partial_cmp(&(*y as f64)).unwrap_or(Ordering::Equal),
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        _ => a.display().cmp(&b.display()),
    }
}

/// 本地时间(秒级时间戳 → 本地时区字段)。Windows 走 SystemTimeToTzSpecificLocalTime;
/// 其余平台退化为 UTC(无第三方依赖可用), 文档注明。
#[cfg(windows)]
fn localtime_fields(secs: i64) -> Vec<(String, i64)> {
    #[repr(C)]
    struct FileTime { low: u32, high: u32 }
    #[repr(C)]
    struct SysTime {
        year: u16, month: u16, wday: u16, day: u16,
        hour: u16, minute: u16, second: u16, ms: u16,
    }
    extern "system" {
        fn FileTimeToSystemTime(ft: *const FileTime, st: *mut SysTime) -> i32;
        fn SystemTimeToTzSpecificLocalTime(tz: *const core::ffi::c_void, utc: *const SysTime, local: *mut SysTime) -> i32;
    }
    // UNIX 秒 → FILETIME(1601 起的 100ns 计数)
    let ticks: u128 = ((secs as i128) + 11_644_473_600i128).max(0) as u128 * 10_000_000u128;
    let ft = FileTime { low: (ticks & 0xffff_ffff) as u32, high: ((ticks >> 32) & 0xffff_ffff) as u32 };
    let mut utc = SysTime { year: 1601, month: 1, wday: 0, day: 1, hour: 0, minute: 0, second: 0, ms: 0 };
    let mut local = SysTime { year: 1601, month: 1, wday: 0, day: 1, hour: 0, minute: 0, second: 0, ms: 0 };
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0 {
            return localtime_utc(secs);
        }
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return localtime_utc(secs);
        }
    }
    vec![
        ("year".into(), local.year as i64),
        ("month".into(), local.month as i64),
        ("day".into(), local.day as i64),
        ("hour".into(), local.hour as i64),
        ("minute".into(), local.minute as i64),
        ("second".into(), local.second as i64),
        ("wday".into(), local.wday as i64),
    ]
}

/// UTC 字段(非 Windows 的退化实现, 也是 Windows 失败时的兜底)
fn localtime_utc(secs: i64) -> Vec<(String, i64)> {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    vec![
        ("year".into(), year),
        ("month".into(), m),
        ("day".into(), d),
        ("hour".into(), rem / 3600),
        ("minute".into(), (rem % 3600) / 60),
        ("second".into(), rem % 60),
        ("wday".into(), (days + 4).rem_euclid(7)),
    ]
}

#[cfg(not(windows))]
fn localtime_fields(secs: i64) -> Vec<(String, i64)> { localtime_utc(secs) }

enum TimeKind {
    Created,
    Accessed,
}

/// 文件时间(UNIX 秒); 取不到 = -1
fn file_time_secs(path: &str, kind: TimeKind) -> i64 {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(_) => return -1,
    };
    let t = match kind {
        TimeKind::Created => meta.created(),
        TimeKind::Accessed => meta.accessed(),
    };
    match t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
        Some(d) => d.as_secs() as i64,
        None => -1,
    }
}

#[cfg(windows)]
fn file_attr_bits(path: &str) -> i64 {
    use std::os::windows::ffi::OsStrExt;
    extern "system" {
        fn GetFileAttributesW(name: *const u16) -> u32;
    }
    let w: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().chain(std::iter::once(0)).collect();
    let a = unsafe { GetFileAttributesW(w.as_ptr()) };
    if a == 0xFFFF_FFFF { -1 } else { a as i64 }
}

#[cfg(not(windows))]
fn file_attr_bits(_path: &str) -> i64 {
    -1
}

/// proc_run 结果表: exit / stdout [, stderr] [, timedout]
fn proc_map(exit: i64, stdout: String, stderr: Option<String>, timedout: bool) -> Value {
    let mut m: Vec<(String, Value)> = Vec::new();
    m.push(("exit".into(), Value::Int(exit)));
    m.push(("stdout".into(), Value::Str(stdout.into())));
    if let Some(e) = stderr {
        m.push(("stderr".into(), Value::Str(e.into())));
    }
    if timedout {
        m.push(("timedout".into(), Value::Bool(true)));
    }
    Value::Map(m)
}

/// 子进程执行: 可选无窗口 / 捕获 stderr / 超时(kill 后 exit=-124, timedout=true)。
fn run_child(prog: &str, cmd_args: &[String], stdin_text: &str, hide: bool, cap_err: bool, timeout_ms: Option<i64>) -> Value {
    use std::io::{Read, Write};
    let mut cmd = std::process::Command::new(prog);
    cmd.args(cmd_args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(if cap_err { std::process::Stdio::piped() } else { std::process::Stdio::null() });
    #[cfg(windows)]
    if hide {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = hide;
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return proc_map(-127, format!("[proc_run error: {}]", e), None, false),
    };
    let child_pid = child.id();
    if let Some(mut sin) = child.stdin.take() {
        let _ = sin.write_all(stdin_text.as_bytes());
    }
    // 管道必须并发读: 子进程输出超过管道缓冲会阻塞在写端(等父进程读), 顺序 wait 会死锁
    let mut out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.read_to_end(&mut b);
        }
        b
    });
    let t_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(mut p) = err_pipe {
            let _ = p.read_to_end(&mut b);
        }
        b
    });
    let mut timedout = false;
    let status = match timeout_ms {
        None => child.wait().ok(),
        Some(ms) => {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ms.max(1) as u64);
            loop {
                match child.try_wait() {
                    Ok(Some(st)) => break Some(st),
                    Ok(None) => {
                        if std::time::Instant::now() >= deadline {
                            timedout = true;
                            // 只 kill 直接子进程不够: 孙进程仍持有管道句柄, 读线程会等到它自然退出。
                            // Windows 用 taskkill /T 终止整棵进程树; 其余平台只能 kill 直接子进程。
                            #[cfg(windows)]
                            {
                                let _ = std::process::Command::new("taskkill")
                                    .args(["/F", "/T", "/PID", &child_pid.to_string()])
                                    .stdout(std::process::Stdio::null())
                                    .stderr(std::process::Stdio::null())
                                    .status();
                            }
                            let _ = child.kill();
                            break child.wait().ok();
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(e) => return proc_map(-126, format!("[proc_run wait error: {}]", e), None, false),
                }
            }
        }
    };
    let out_b = t_out.join().unwrap_or_default();
    let err_b = t_err.join().unwrap_or_default();
    let code = if timedout {
        -124
    } else {
        status.and_then(|s| s.code()).map(|c| c as i64).unwrap_or(-1)
    };
    let stderr = if cap_err { Some(String::from_utf8_lossy(&err_b).to_string()) } else { None };
    proc_map(code, String::from_utf8_lossy(&out_b).to_string(), stderr, timedout)
}

pub fn rt_error_text(e: &RtError) -> String {
    err_text(e)
}

/// Vec/Map methods that mutate the variable binding.
fn is_mutating_method(m: &str) -> bool {
    matches!(m, "push" | "pop" | "sort" | "clear" | "insert" | "remove" | "set")
}

fn int_of(v: &Value) -> i64 {
    match v {
        Value::Int(i) => *i,
        Value::Float(f) => *f as i64,
        Value::Bool(b) => *b as i64,
        _ => 0,
    }
}

fn num_as_f64(v: &Value) -> f64 {
    match v {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        _ => 0.0,
    }
}

fn err_text(e: &RtError) -> String {
    match e {
        RtError::Msg(m) => m.clone(),
        RtError::Propagate(v) => format!("Err({})", v.display()),
        RtError::Return(v) => format!("return({})", v.display()),
        RtError::Exit(c) => format!("exit({})", c),
    }
}

fn err_value(e: &RtError) -> Value {
    match e {
        RtError::Msg(m) => Value::Str(m.clone().into()),
        RtError::Propagate(v) => v.clone(),
        RtError::Return(v) => v.clone(),
        RtError::Exit(c) => Value::Int(*c),
    }
}


/// Value 的调试短摘要
pub fn value_short(v: &Value) -> String {
    match v {
        Value::Int(i) => format!("{}", i),
        Value::Float(f) => format!("{}", f),
        Value::Bool(b) => format!("{}", b),
        Value::Str(s) => {
            let t: String = s.chars().take(24).collect();
            format!("\"{}\"", t)
        }
        Value::Vec(items) => format!("Vec[{}]", items.len()),
        Value::Map(m) => format!("Map[{}]", m.len()),
        Value::Option { some, .. } => if *some { "Some".into() } else { "None".into() },
        Value::Result { .. } => "Result".into(),
        Value::Unit => "()".into(),
        Value::Closure { .. } => "closure".into(),
        other => format!("{:?}", other),
    }
}

// ---- db 内建模块（文件 JSONL 存储;仅解释器运行）----

fn db_value_to_json(v: &Value) -> String {
    match v {
        Value::Int(i) => format!("{}", i),
        Value::Float(f) => format!("{}", f),
        Value::Bool(b) => format!("{}", b),
        Value::Str(s) => format!("\"{}\"", s.replace('"', "\\\"")),
        Value::Struct { fields, .. } => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(k, fv)| format!("\"{}\":{}", k, db_value_to_json(fv)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Unit => "null".into(),
        other => format!("\"{}\"", value_short(other)),
    }
}

/// JSON 对象行 → 键值字符串表（值去引号）
fn db_parse_row(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let n = bytes.len();
    while i < n {
        // 找 "key":
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let ks = i + 1;
        let mut ke = ks;
        while ke < n && bytes[ke] != b'"' {
            ke += 1;
        }
        let key = line[ks..ke].to_string();
        i = ke + 1;
        while i < n && (bytes[i] == b' ' || bytes[i] == b':') {
            i += 1;
        }
        // 值: 字符串(去引号)或原始
        let mut vs = i;
        let mut ve = vs;
        if i < n && bytes[i] == b'"' {
            vs = i + 1;
            i += 1;
            while i < n && bytes[i] != b'"' {
                i += 1;
            }
            ve = i;
            i += 1;
        } else {
            while i < n && bytes[i] != b',' && bytes[i] != b'}' {
                i += 1;
            }
            ve = i;
        }
        let val = line[vs..ve].to_string();
        out.push((key, val));
        while i < n && bytes[i] != b',' {
            if bytes[i] == b'}' {
                break;
            }
            i += 1;
        }
        if i < n && bytes[i] == b',' {
            i += 1;
        }
    }
    out
}

/// 解析 SQL 子集：SELECT * FROM <table> [ORDER BY <col> [DESC]]
fn db_parse_sql(sql: &str) -> (String, Option<String>, bool) {
    let mut table = String::new();
    let mut order_col = None;
    let mut desc = false;
    let upper = sql.to_uppercase();
    if let Some(fi) = upper.find("FROM ") {
        let rest = &sql[fi + 5..];
        let mut t = String::new();
        for c in rest.chars() {
            if c.is_whitespace() {
                break;
            }
            t.push(c);
        }
        table = t;
    }
    if let Some(oi) = upper.find("ORDER BY ") {
        let rest = &sql[oi + 9..];
        let mut col = String::new();
        for c in rest.chars() {
            if c.is_whitespace() {
                break;
            }
            col.push(c);
        }
        order_col = Some(col);
        desc = upper[oi..].contains("DESC");
    }
    (table, order_col, desc)
}

impl Interp {
    fn call_db_method(&mut self, method: &str, args: &[Value]) -> Result<Value, RtError> {
        match method {
            "init" => {
                let path = match args.first() {
                    Some(Value::Str(p)) => p.to_string(),
                    _ => return Err(RtError::msg("db.init 需要文件路径")),
                };
                // 初始化: 记录连接路径并确保文件可写(不存在则创建); 返回 Result 与 D16 一致
                self.db_cur_path = path.clone();
                match std::fs::OpenOptions::new().append(true).create(true).open(&path) {
                    Ok(_) => Ok(Value::Result { ok: true, value: Box::new(Value::Unit) }),
                    Err(e) => Ok(Value::Result { ok: false, value: Box::new(Value::Str(format!("db.init: {}", e).into())) }),
                }
            }
            "insert" => {
                let table = args.first().map(db_table_arg).unwrap_or_default();
                let record = args.get(1).cloned().unwrap_or(Value::Unit);
                let path = self.db_path();
                let mut line = format!("{{\"__table\":\"{}\",", table);
                match &record {
                    Value::Struct { fields, .. } => {
                        let parts: Vec<String> = fields
                            .iter()
                            .map(|(k, fv)| format!("\"{}\":{}", k, db_value_to_json(fv)))
                            .collect();
                        line.push_str(&parts.join(","));
                    }
                    other => {
                        line.push_str(&format!("\"value\":{}", db_value_to_json(other)));
                    }
                }
                line.push_str("}\n");
                let mut f = std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(&path)
                    .map_err(|e| RtError::msg(format!("db.insert: {}", e)))?;
                use std::io::Write;
                f.write_all(line.as_bytes())
                    .map_err(|e| RtError::msg(format!("db.insert: {}", e)))?;
                Ok(Value::Unit)
            }
            "query" => {
                let sql = args.first().map(|v| v.display()).unwrap_or_default();
                let (table, order_col, desc) = db_parse_sql(&sql);
                let path = self.db_path();
                let content = std::fs::read_to_string(&path).unwrap_or_default();
                let mut rows: Vec<Vec<(String, String)>> = Vec::new();
                for line in content.lines() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let row = db_parse_row(line);
                    let t = row.iter().find(|(k, _)| k == "__table").map(|(_, v)| v.clone()).unwrap_or_default();
                    if t == table {
                        rows.push(row);
                    }
                }
                if let Some(col) = order_col {
                    rows.sort_by(|a, b| {
                        let av = a.iter().find(|(k, _)| k == &col).map(|(_, v)| v.clone()).unwrap_or_default();
                        let bv = b.iter().find(|(k, _)| k == &col).map(|(_, v)| v.clone()).unwrap_or_default();
                        let ord = av.cmp(&bv);
                        if desc { ord.reverse() } else { ord }
                    });
                }
                // 每行 → Map<String, String>(值字符串)
                let maps: Vec<Value> = rows
                    .into_iter()
                    .map(|row| {
                        let entries: Vec<(String, Value)> = row
                            .into_iter()
                            .filter(|(k, _)| k != "__table")
                            .map(|(k, v)| (k, Value::Str(v.into())))
                            .collect();
                        Value::Map(entries)
                    })
                    .collect();
                Ok(Value::Vec(std::sync::Arc::new(maps)))
            }
            "delete" => {
                let table = args.first().map(db_table_arg).unwrap_or_default();
                let id = args.get(1).map(|v| v.display()).unwrap_or_default();
                let path = self.db_path();
                let content = std::fs::read_to_string(&path).unwrap_or_default();
                let mut kept = String::new();
                for line in content.lines() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let row = db_parse_row(line);
                    let t = row.iter().find(|(k, _)| k == "__table").map(|(_, v)| v.clone()).unwrap_or_default();
                    let rid = row.iter().find(|(k, _)| k == "id").map(|(_, v)| v.clone()).unwrap_or_default();
                    if !(t == table && rid == id) {
                        kept.push_str(line);
                        kept.push('\n');
                    }
                }
                let _ = std::fs::write(&path, kept);
                Ok(Value::Unit)
            }
            _ => Err(RtError::msg(format!("db 无方法 {}", method))),
        }
    }

    fn db_path(&self) -> String {
        // 最近一次 init 的路径（缺省 account.db）
        self.db_cur_path.clone()
    }
}

fn db_table_arg(v: &Value) -> String {
    match v {
        Value::Str(s) => s.to_string(),
        other => value_short(other),
    }
}

// ---- http 内建模块（std::net;仅解释器运行）----

impl Interp {
    fn call_http_method(&mut self, method: &str, args: &[Value]) -> Result<Value, RtError> {
        match method {
            "get" => {
                let url = args.first().map(|v| v.display()).unwrap_or_default();
                match http_get(&url) {
                    Ok(body) => Ok(Value::Result { ok: true, value: Box::new(Value::Str(body.into())) }),
                    Err(e) => Ok(Value::Result { ok: false, value: Box::new(Value::Str(e.into())) }),
                }
            }
            _ => Err(RtError::msg(format!("http 无方法 {}", method))),
        }
    }
}

/// HTTP GET（HTTP/1.0 连接关闭即响应尾）
fn http_get(url: &str) -> Result<String, String> {
    use std::io::{Read, Write};
    // 解析 http://host[:port]/path
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "仅支持 http:// URL".to_string())?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.find(':') {
        Some(i) => (
            &hostport[..i],
            hostport[i + 1..].parse::<u16>().unwrap_or(80),
        ),
        None => (hostport, 80),
    };
    let addr = format!("{}:{}", host, port);
    let mut stream = std::net::TcpStream::connect(&addr)
        .map_err(|e| format!("连接失败 {}: {}", addr, e))?;
    let req = format!(
        "GET {} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
        path, host
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("发送失败: {}", e))?;
    let mut resp = Vec::new();
    stream
        .read_to_end(&mut resp)
        .map_err(|e| format!("读取失败: {}", e))?;
    let text = String::from_utf8_lossy(&resp).into_owned();
    // 状态行检查
    let status = text.lines().next().unwrap_or("").to_string();
    if !status.contains("200") {
        return Err(format!("HTTP {}", status));
    }
    // HTTP/1.0: 空行后为 body
    match text.find("\r\n\r\n") {
        Some(i) => Ok(text[i + 4..].to_string()),
        None => Ok(text),
    }
}
