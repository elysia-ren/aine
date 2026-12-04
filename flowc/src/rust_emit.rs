//! D16: Aine → Rust 代码发射器(Rust 后端 PoC)。
//!
//! 前端(lex/parse/resolve/typeck)全复用;本模块把宿主 AST 发射为 Rust 源码。
//! 设计:SD-1 64 位域(wrap+panic 语义与宿主一致);SD-9 容器取值 Option;
//! 值语义 = 容器赋值/传参 .clone();Map 插入序(__Map);D15 字符语义;W34 缺臂 = rustc 原生拒绝。

use crate::ast::*;
use std::collections::HashMap as StdMap;

// 块尾模式: Stmt=语句位(恒分号) FnBody=函数体(cur_ret 决定) Expr=表达式位(infer 决定)
#[derive(Clone, Copy, PartialEq)]
enum BlockMode { Stmt, FnBody, Expr }

const PRELUDE: &str = r#"// 本文件由 Aine Rust 后端自动生成
#![allow(unused)]

fn __add(a: i64, b: i64) -> i64 { a.wrapping_add(b) }
fn __sub(a: i64, b: i64) -> i64 { a.wrapping_sub(b) }
fn __mul(a: i64, b: i64) -> i64 { a.wrapping_mul(b) }
fn __div(a: i64, b: i64) -> i64 {
    if b == 0 { eprintln!("除零错误"); std::process::exit(101); }
    if a == i64::MIN && b == -1 { eprintln!("除法溢出: i64 最小值除以 -1"); std::process::exit(101); }
    a.wrapping_div(b)
}
fn __rem(a: i64, b: i64) -> i64 {
    if b == 0 { eprintln!("除零错误"); std::process::exit(101); }
    if a == i64::MIN && b == -1 { eprintln!("取余溢出: i64 最小值对 -1"); std::process::exit(101); }
    a.wrapping_rem(b)
}
fn __neg(a: i64) -> i64 {
    if a == i64::MIN { eprintln!("取负溢出: i64 最小值"); std::process::exit(101); }
    -a
}
fn __shl(a: i64, b: i64) -> i64 {
    if b < 0 || b > 63 { eprintln!("移位量越界: {}", b); std::process::exit(101); }
    ((a as u64) << b) as i64
}
fn __shr(a: i64, b: i64) -> i64 {
    if b < 0 || b > 63 { eprintln!("移位量越界: {}", b); std::process::exit(101); }
    a >> b
}
fn __strcat(a: &str, b: &str) -> String { format!("{}{}", a, b) }
fn __fnum(v: f64) -> String {
    if v == (v as i64) as f64 && v >= -1e15 && v <= 1e15 { format!("{:.1}", v) } else { __g(v) }
}
fn __g(v: f64) -> String {
    if v == 0.0 { return "0".to_string(); }
    let mag = v.abs().log10().floor() as i32;
    if mag < -5 || mag >= 6 {
        let mut s = format!("{:.5e}", v);
        if let Some(p) = s.find('e') {
            let (m, ex) = s.split_at(p);
            let m2 = m.trim_end_matches('0').trim_end_matches('.');
            s = format!("{}{}", m2, ex);
        }
        s
    } else {
        let dec = (5 - mag).max(0) as usize;
        let mut s = format!("{:.*}", dec, v);
        if s.contains('.') { while s.ends_with('0') { s.pop(); } if s.ends_with('.') { s.pop(); } }
        s
    }
}

#[derive(Clone, PartialEq, Debug)]
struct __Map<V> { keys: Vec<String>, vals: Vec<V> }
impl<V: Clone> __Map<V> {
    fn new() -> Self { __Map { keys: Vec::new(), vals: Vec::new() } }
    fn insert(&mut self, k: String, v: V) {
        if let Some(i) = self.keys.iter().position(|x| x == &k) { self.vals[i] = v; }
        else { self.keys.push(k); self.vals.push(v); }
    }
    fn get(&self, k: &str) -> Option<&V> {
        self.keys.iter().position(|x| x == k).and_then(|i| self.vals.get(i))
    }
    fn len(&self) -> i64 { self.keys.len() as i64 }
    fn contains(&self, k: &str) -> bool { self.keys.iter().any(|x| x == k) }
    fn remove(&mut self, k: &str) {
        if let Some(i) = self.keys.iter().position(|x| x == k) { self.keys.remove(i); self.vals.remove(i); }
    }
    fn keys(&self) -> Vec<String> { self.keys.clone() }
    fn values(&self) -> Vec<V> { self.vals.clone() }
}

trait __Disp { fn __disp(&self) -> String; }
impl __Disp for () { fn __disp(&self) -> String { "()".to_string() } }
impl __Disp for i64 { fn __disp(&self) -> String { self.to_string() } }
impl __Disp for f64 { fn __disp(&self) -> String { __fnum(*self) } }
impl __Disp for bool { fn __disp(&self) -> String { if *self { "true".into() } else { "false".into() } } }
impl __Disp for String { fn __disp(&self) -> String { self.clone() } }
impl<T: __Disp> __Disp for Vec<T> {
    fn __disp(&self) -> String {
        let parts: Vec<String> = self.iter().map(|x| x.__disp()).collect();
        format!("[{}]", parts.join(", "))
    }
}
impl<V: __Disp> __Disp for __Map<V> {
    fn __disp(&self) -> String {
        if self.keys.is_empty() { return "{  }".to_string(); }
        let parts: Vec<String> = (0..self.keys.len())
            .map(|i| format!("{}: {}", self.keys[i], self.vals[i].__disp())).collect();
        format!("{{ {} }}", parts.join(", "))
    }
}
impl<T: __Disp> __Disp for Option<T> {
    fn __disp(&self) -> String {
        match self { Some(x) => format!("Some({})", x.__disp()), None => "None".into() }
    }
}
impl<T: __Disp, E: __Disp> __Disp for Result<T, E> {
    fn __disp(&self) -> String {
        match self {
            Ok(x) => format!("Ok({})", x.__disp()),
            Err(e) => format!("Err({})", e.__disp()),
        }
    }
}

fn __cli_args() -> Vec<String> { std::env::args().skip(1).collect() }
fn __now() -> i64 { use std::time::{SystemTime, UNIX_EPOCH}; SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }
fn __now_ms() -> i64 { use std::time::{SystemTime, UNIX_EPOCH}; SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }
fn __read_line() -> String { let mut b = String::new(); use std::io::BufRead; std::io::stdin().lock().read_line(&mut b).unwrap_or(0); b.trim_end_matches('\n').trim_end_matches('\r').to_string() }
fn __write_file(p: &str, c: &str) -> bool { std::fs::write(p, c).is_ok() }
fn __append_file(p: &str, c: &str) -> bool { use std::io::Write; if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) { f.write_all(c.as_bytes()).is_ok() } else { false } }
fn __file_exists(p: &str) -> bool { std::path::Path::new(p).exists() }
fn __b64_encode_bytes(v: &Vec<i64>) -> String {
    let bytes: Vec<u8> = v.iter().map(|x| *x as u8).collect();
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(CHARS[(b[0] >> 2) as usize] as char);
        out.push(CHARS[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { CHARS[(((b[1] & 0x0F) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { CHARS[(b[2] & 0x3F) as usize] as char } else { '=' });
    }
    out
}
fn __b64_encode_str(s: &str) -> String { let b: Vec<i64> = s.bytes().map(|x| x as i64).collect(); __b64_encode_bytes(&b) }
fn __b64_decode(s: &str) -> Vec<i64> {
    let rev = |c: u8| -> Option<u8> { match c { b'A'..=b'Z' => Some(c - b'A'), b'a'..=b'z' => Some(c - b'a' + 26), b'0'..=b'9' => Some(c - b'0' + 52), b'+' => Some(62), b'/' => Some(63), _ => None } };
    let bytes: Vec<u8> = s.bytes().filter(|c| *c != b'=' && *c != b'\n' && *c != b'\r').collect();
    let mut out: Vec<i64> = Vec::new();
    for chunk in bytes.chunks(4) {
        let b = [rev(chunk[0]).unwrap_or(0), rev(*chunk.get(1).unwrap_or(&b'A')).unwrap_or(0), rev(*chunk.get(2).unwrap_or(&b'A')).unwrap_or(0), rev(*chunk.get(3).unwrap_or(&b'A')).unwrap_or(0)];
        out.push(((b[0] << 2) | (b[1] >> 4)) as i64);
        if chunk.len() > 2 { out.push(((b[1] << 4) | (b[2] >> 2)) as i64); }
        if chunk.len() > 3 { out.push(((b[2] << 6) | b[3]) as i64); }
    }
    out
}
fn __to_bytes(s: &str) -> Vec<i64> { s.bytes().map(|x| x as i64).collect() }
// ---- 动态值(宿主异构 Map/数组语义跟随; W54-b) ----
#[derive(Clone, PartialEq, Debug)]
enum __Val { I(i64), F(f64), B(bool), S(String), V(Vec<__Val>), M(__Map<__Val>), N }
impl From<i64> for __Val { fn from(v: i64) -> Self { __Val::I(v) } }
impl From<f64> for __Val { fn from(v: f64) -> Self { __Val::F(v) } }
impl From<bool> for __Val { fn from(v: bool) -> Self { __Val::B(v) } }
impl From<String> for __Val { fn from(v: String) -> Self { __Val::S(v) } }
impl From<&str> for __Val { fn from(v: &str) -> Self { __Val::S(v.to_string()) } }
impl From<__Map<__Val>> for __Val { fn from(v: __Map<__Val>) -> Self { __Val::M(v) } }
// SD-18: 同构标量值 Map → 动态值(json_encode 链上的 Into 汇流; compiler_service 形态)
macro_rules! impl_val_from_scalar_map {
    ($t:ty, $ctor:expr) => {
        impl From<__Map<$t>> for __Val {
            fn from(v: __Map<$t>) -> Self {
                let mut m2 = __Map::new();
                for i in 0..v.keys.len() { m2.insert(v.keys[i].clone(), $ctor(v.vals[i].clone())); }
                __Val::M(m2)
            }
        }
    };
}
impl_val_from_scalar_map!(String, __Val::S);
impl_val_from_scalar_map!(i64, __Val::I);
impl_val_from_scalar_map!(f64, __Val::F);
impl_val_from_scalar_map!(bool, __Val::B);
impl<T: Into<__Val>> From<Vec<T>> for __Val { fn from(v: Vec<T>) -> Self { __Val::V(v.into_iter().map(|x| x.into()).collect()) } }
impl __Disp for __Val {
    fn __disp(&self) -> String {
        match self {
            __Val::I(i) => i.to_string(),
            __Val::F(f) => { let s2 = format!("{}", f); if s2.contains('.') || s2.contains('e') || s2.contains('E') { s2 } else { format!("{}.0", s2) } }
            __Val::B(b) => b.to_string(),
            __Val::S(s2) => s2.clone(),
            __Val::V(items) => format!("[{}]", items.iter().map(|v| v.__disp()).collect::<Vec<_>>().join(", ")),
            __Val::M(m) => format!("{{ {} }}", (0..m.keys.len()).map(|i| format!("{}: {}", m.keys[i], m.vals[i].__disp())).collect::<Vec<_>>().join(", ")),
            __Val::N => "None".to_string(),
        }
    }
}
fn __json_str_escape(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}
fn __json_encode_val_ref(v: &__Val) -> String {
    match v {
        __Val::I(i) => i.to_string(),
        __Val::F(f) => { if *f == f.trunc() && f.abs() < 1e15 { format!("{}", *f as i64) } else { format!("{}", f) } }
        __Val::B(b) => if *b { "true".to_string() } else { "false".to_string() },
        __Val::S(s2) => { let mut o = String::new(); __json_str_escape(s2, &mut o); o }
        __Val::N => "null".to_string(),
        __Val::V(items) => format!("[{}]", items.iter().map(__json_encode_val_ref).collect::<Vec<_>>().join(",")),
        __Val::M(m) => {
            let mut o = String::from("{");
            let parts: Vec<String> = (0..m.keys.len()).map(|i| { let mut k2 = String::new(); __json_str_escape(&m.keys[i], &mut k2); format!("{}:{}", k2, __json_encode_val_ref(&m.vals[i])) }).collect();
            o.push_str(&parts.join(","));
            o.push('}');
            o
        }
    }
}
fn __json_encode_val(v: &__Val) -> String { __json_encode_val_ref(v) }
// SD-18: 动态值遍历(镜像宿主 Value 动态 Map/Vec 语义 — compiler_service 注解谎言修复)
fn __val_get(v: &__Val, k: &str) -> __Val {
    match v { __Val::M(m) => m.get(k).cloned().unwrap_or(__Val::N), _ => __Val::N }
}
fn __val_or_v<T: Into<__Val>>(v: __Val, d: T) -> __Val {
    match v { __Val::N => d.into(), o => o }
}
fn __val_len(v: &__Val) -> i64 {
    match v { __Val::V(items) => items.len() as i64, __Val::M(m) => m.keys.len() as i64, __Val::S(s) => s.chars().count() as i64, _ => 0 }
}
fn __val_idx(v: &__Val, i: i64) -> __Val {
    match v {
        __Val::V(items) => {
            if i < 0 || i as usize >= items.len() { eprintln!("运行时错误: 索引越界: idx={} len={}", i, items.len()); std::process::exit(101); }
            items[i as usize].clone()
        }
        _ => __Val::N,
    }
}
fn __json_decode(s: &str) -> __Val {
    match __json_decode_val(s) {
        Ok(v) => v,
        Err(e) => { eprintln!("json_decode 错误: {}", e); std::process::exit(101); }
    }
}
struct __Jp { cs: Vec<char>, i: usize }
impl __Jp {
    fn skip_ws(&mut self) { while self.i < self.cs.len() && self.cs[self.i].is_whitespace() { self.i += 1; } }
    fn peek(&self) -> Option<char> { self.cs.get(self.i).copied() }
    fn expect(&mut self, kw: &str) -> Result<(), String> {
        for ch in kw.chars() {
            if self.peek() != Some(ch) { return Err(format!("json_decode: 期望 {}", kw)); }
            self.i += 1;
        }
        Ok(())
    }
    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some('"') { return Err("json_decode: 期望字符串".to_string()); }
        self.i += 1;
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Err("json_decode: 字符串未闭合".to_string()),
                Some('"') => { self.i += 1; return Ok(out); }
                Some('\\') => {
                    self.i += 1;
                    match self.peek() {
                        Some('"') => { out.push('"'); self.i += 1; }
                        Some('\\') => { out.push('\\'); self.i += 1; }
                        Some('/') => { out.push('/'); self.i += 1; }
                        Some('n') => { out.push('\n'); self.i += 1; }
                        Some('r') => { out.push('\r'); self.i += 1; }
                        Some('t') => { out.push('\t'); self.i += 1; }
                        Some('b') => { out.push('\u{08}'); self.i += 1; }
                        Some('f') => { out.push('\u{0c}'); self.i += 1; }
                        Some('u') => {
                            self.i += 1;
                            let hex: String = self.cs[self.i..self.i + 4].iter().collect();
                            self.i += 4;
                            let cp = u32::from_str_radix(&hex, 16).map_err(|_| "json_decode: 非法 \\u".to_string())?;
                            out.push(char::from_u32(cp).unwrap_or('?'));
                        }
                        _ => return Err("json_decode: 非法转义".to_string()),
                    }
                }
                Some(c) => { out.push(c); self.i += 1; }
            }
        }
    }
    fn parse_number(&mut self) -> Result<__Val, String> {
        let start = self.i;
        let mut is_float = false;
        if self.peek() == Some('-') { self.i += 1; }
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() { self.i += 1; }
            else if c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-' { is_float = true; self.i += 1; }
            else { break; }
        }
        let text: String = self.cs[start..self.i].iter().collect();
        if text.is_empty() || text == "-" { return Err("json_decode: 非法数字".to_string()); }
        if is_float { text.parse::<f64>().map(__Val::F).map_err(|_| "json_decode: 非法浮点数".to_string()) }
        else { text.parse::<i64>().map(__Val::I).map_err(|_| "json_decode: 整数溢出".to_string()) }
    }
    fn parse_value(&mut self) -> Result<__Val, String> {
        self.skip_ws();
        match self.peek() {
            None => Err("json_decode: 输入为空".to_string()),
            Some('n') => { self.expect("null")?; Ok(__Val::N) }
            Some('t') => { self.expect("true")?; Ok(__Val::B(true)) }
            Some('f') => { self.expect("false")?; Ok(__Val::B(false)) }
            Some('"') => Ok(__Val::S(self.parse_string()?)),
            Some('[') => {
                self.i += 1;
                let mut items: Vec<__Val> = Vec::new();
                self.skip_ws();
                if self.peek() == Some(']') { self.i += 1; return Ok(__Val::V(items)); }
                loop {
                    items.push(self.parse_value()?);
                    self.skip_ws();
                    match self.peek() {
                        Some(',') => { self.i += 1; }
                        Some(']') => { self.i += 1; return Ok(__Val::V(items)); }
                        _ => return Err("json_decode: 期望 , 或 ]".to_string()),
                    }
                }
            }
            Some('{') => {
                self.i += 1;
                let mut m: __Map<__Val> = __Map::new();
                self.skip_ws();
                if self.peek() == Some('}') { self.i += 1; return Ok(__Val::M(m)); }
                loop {
                    self.skip_ws();
                    let k = self.parse_string()?;
                    self.skip_ws();
                    if self.peek() != Some(':') { return Err("json_decode: 期望 :".to_string()); }
                    self.i += 1;
                    let v = self.parse_value()?;
                    m.insert(k, v);
                    self.skip_ws();
                    match self.peek() {
                        Some(',') => { self.i += 1; }
                        Some('}') => { self.i += 1; return Ok(__Val::M(m)); }
                        _ => return Err("json_decode: 期望 , 或 }".to_string()),
                    }
                }
            }
            _ => self.parse_number(),
        }
    }
}
fn __json_decode_val(s: &str) -> Result<__Val, String> {
    let mut p = __Jp { cs: s.chars().collect(), i: 0 };
    p.skip_ws();
    let v = p.parse_value()?;
    p.skip_ws();
    if p.i < p.cs.len() { return Err(format!("json_decode: 第 {} 字符后有残留", p.i)); }
    Ok(v)
}
impl<V: Clone> Default for __Map<V> {
    fn default() -> Self { __Map::new() }
}
fn __read_bytes(p: &str) -> Vec<i64> {
    match std::fs::read(p) {
        Ok(b) => b.iter().map(|x| *x as i64).collect(),
        Err(e) => { eprintln!("[read_bytes error: {}]", e); Vec::new() }
    }
}
fn __write_bytes(p: &str, data: &Vec<i64>) -> bool {
    let bytes: Vec<u8> = data.iter().map(|x| *x as u8).collect();
    std::fs::write(p, bytes).is_ok()
}
fn __file_list(p: &str) -> Vec<String> { std::fs::read_dir(p).map(|rd| rd.filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string())).collect()).unwrap_or_default() }
fn __sleep(ms: i64) { std::thread::sleep(std::time::Duration::from_millis(ms.max(0) as u64)); }
fn __env(k: &str) -> String { std::env::var(k).unwrap_or_default() }
fn __vslice<T: Clone>(v: &Vec<T>, a: i64, b: i64) -> Vec<T> {
    let s = (a.max(0) as usize).min(v.len());
    let e = (b.max(0) as usize).min(v.len());
    if s >= e { Vec::new() } else { v[s..e].to_vec() }
}
fn __try_opt<T>(o: Option<T>) -> T {
    match o { Some(v) => v, None => { eprintln!("错误: None 传播到顶层"); std::process::exit(101); } }
}
fn __try_res<T, E: std::fmt::Display>(r: Result<T, E>) -> T {
    match r { Ok(v) => v, Err(e) => { eprintln!("错误: {}", e); std::process::exit(101); } }
}
fn __len_s(s: &String) -> i64 { s.chars().count() as i64 }
fn __char_at(s: &String, i: i64) -> String {
    match s.chars().nth(i as usize) {
        Some(c) => c.to_string(),
        None => { eprintln!("字符串索引越界: idx={}", i); std::process::exit(101); }
    }
}
fn __substr(s: &String, a: i64, b: i64) -> String {
    s.chars().skip(a.max(0) as usize).take((b - a).max(0) as usize).collect()
}
fn __push<T: Clone>(v: &mut Vec<T>, x: T) -> Vec<T> { v.push(x); v.clone() }
fn __pop<T: Clone>(v: &mut Vec<T>) -> Option<T> { v.pop() }
fn __vset<T: Clone>(v: &mut Vec<T>, i: i64, x: T) -> Vec<T> {
    if i < 0 || i as usize >= v.len() { eprintln!("索引越界: idx={} len={}", i, v.len()); std::process::exit(101); }
    v[i as usize] = x; v.clone()
}
fn __vinsert<T: Clone>(v: &mut Vec<T>, i: i64, x: T) -> Vec<T> {
    let p = if i < 0 { 0usize } else { (i as usize).min(v.len()) };
    v.insert(p, x); v.clone()
}
fn __vremove<T: Clone>(v: &mut Vec<T>, i: i64) -> Vec<T> {
    if i < 0 || i as usize >= v.len() { eprintln!("索引越界: idx={} len={}", i, v.len()); std::process::exit(101); }
    v.remove(i as usize); v.clone()
}
fn __vconcat<T: Clone>(a: &Vec<T>, b: &Vec<T>) -> Vec<T> {
    let mut r = a.clone(); r.extend(b.iter().cloned()); r
}
fn __vsort<T: __Disp>(v: &mut Vec<T>) { v.sort_by(|a, b| a.__disp().cmp(&b.__disp())); }
fn __read_file(p: &str) -> String {
    match std::fs::read_to_string(p) { Ok(s) => s, Err(e) => format!("[read_file error: {}]", e) }
}
fn __map_get_i(m: &__Map<i64>, k: &str) -> i64 {
    match m.get(k) { Some(v) => *v, None => { eprintln!("Map 中不存在键: {}", k); std::process::exit(101); } }
}
fn __map_get_s(m: &__Map<String>, k: &str) -> String {
    match m.get(k) { Some(v) => v.clone(), None => { eprintln!("Map 中不存在键: {}", k); std::process::exit(101); } }
}
fn __mget<V: Clone>(m: &__Map<V>, k: &str) -> V {
    match m.get(k) { Some(v) => v.clone(), None => { eprintln!("Map 中不存在键: {}", k); std::process::exit(101); } }
}
fn __bytes_to_string(bytes: &Vec<i64>) -> String {
    let mut r = String::new();
    for b in bytes { r.push(*b as u8 as char); }
    r
}

// ===== UI 运行时 (SD-16 双模) =====
// 编译产物 = 真窗口(Win32 原生控件); AINE_UI_HEADLESS=1 = 无头(仅建模型, 不进消息循环)。
// 解释执行(aine run)恒为无头语义, 与此处无头分支一致。
#[repr(C)]
struct __MsgW { hwnd: isize, message: u32, wparam: usize, lparam: isize, time: u32, ptx: i32, pty: i32 }
#[repr(C)]
struct __WndClassW { style: u32, proc_: usize, cls_extra: i32, wnd_extra: i32, inst: isize, icon: isize, cursor: isize, brush: isize, menu: *const u16, class: *const u16, icon_sm: isize }
#[repr(C)]
struct __RectW { l: i32, t: i32, r: i32, b: i32 }

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(wc: *const __WndClassW) -> u16;
    fn CreateWindowExW(ex: u32, cls: *const u16, text: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, inst: isize, param: isize) -> isize;
    fn ShowWindow(h: isize, cmd: i32) -> i32;
    fn GetMessageW(msg: *mut __MsgW, h: isize, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const __MsgW) -> i32;
    fn DispatchMessageW(msg: *const __MsgW) -> isize;
    fn SendMessageW(h: isize, m: u32, w: usize, l: isize) -> isize;
    fn GetWindowTextW(h: isize, buf: *mut u16, max: i32) -> i32;
    fn SetWindowTextW(h: isize, text: *const u16) -> i32;
    fn PostQuitMessage(code: i32);
    fn DefWindowProcW(h: isize, m: u32, w: usize, l: isize) -> isize;
    fn GetClientRect(h: isize, r: *mut __RectW) -> i32;
    fn DestroyWindow(h: isize) -> i32;
    fn PostMessageW(h: isize, m: u32, w: usize, l: isize) -> i32;
    fn GetWindowLongPtrW(h: isize, idx: i32) -> isize;
    fn SetWindowLongPtrW(h: isize, idx: i32, v: isize) -> isize;
}
#[link(name = "gdi32")]
extern "system" {
    fn GetStockObject(i: i32) -> isize;
    fn CreateFontW(h: i32, w: i32, esc: i32, orient: i32, weight: i32, italic: u32, underline: u32, strikeout: u32, charset: u32, out_prec: u32, clip_prec: u32, quality: u32, pitch: u32, face: *const u16) -> isize;
}

fn __wstr(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

const __UIK_WINDOW: u8 = 0;
const __UIK_TEXT: u8 = 1;
const __UIK_INPUT: u8 = 2;
const __UIK_BUTTON: u8 = 3;
const __UIK_LIST: u8 = 4;

struct __UiWidget { kind: u8, hwnd: isize, cb: String, items: Vec<String>, sel: i32, y: i32, cw: i32, text: String,
    cb_fn: usize, cap: Option<Box<dyn std::any::Any + Send>>, comp: String, bind_field: String }
static __UI_WS: std::sync::OnceLock<std::sync::Mutex<Vec<__UiWidget>>> = std::sync::OnceLock::new();
fn __ui_ws() -> std::sync::MutexGuard<'static, Vec<__UiWidget>> {
    __UI_WS.get_or_init(|| std::sync::Mutex::new(Vec::new())).lock().unwrap()
}
static __UI_CBS: std::sync::OnceLock<std::sync::Mutex<Vec<(String, usize)>>> = std::sync::OnceLock::new();
fn __ui_cbs() -> std::sync::MutexGuard<'static, Vec<(String, usize)>> {
    __UI_CBS.get_or_init(|| std::sync::Mutex::new(Vec::new())).lock().unwrap()
}
static __UI_HEADLESS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
fn __ui_headless() -> bool {
    *__UI_HEADLESS.get_or_init(|| std::env::var("AINE_UI_HEADLESS").map(|v| v != "0").unwrap_or(false))
}

// ---- SD-16b: 项级组件运行时(状态/重渲染/bind 同步/捕获/行布局) ----
static __UI_ROOT_HWND: std::sync::OnceLock<std::sync::Mutex<isize>> = std::sync::OnceLock::new();
static __UI_ROOT_WIN: std::sync::OnceLock<std::sync::Mutex<isize>> = std::sync::OnceLock::new();
fn __ui_root_hwnd() -> isize { *__UI_ROOT_HWND.get_or_init(|| std::sync::Mutex::new(0)).lock().unwrap() }
fn __ui_set_root(h: i64) {
    // 双记: 句柄(注册表 1-based, 布局/取值空间) + Win32 hwnd(消息投递空间)
    *__UI_ROOT_HWND.get_or_init(|| std::sync::Mutex::new(0)).lock().unwrap() = h as isize;
    let win = { let ws = __ui_ws(); ws.get((h.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)).map(|w| w.hwnd).unwrap_or(0) };
    *__UI_ROOT_WIN.get_or_init(|| std::sync::Mutex::new(0)).lock().unwrap() = win;
}
static __UI_RENDER_FN: std::sync::OnceLock<std::sync::Mutex<usize>> = std::sync::OnceLock::new();
static __UI_BINDVALS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<(String, String), String>>> = std::sync::OnceLock::new();
static __UI_ROWCTX: std::sync::OnceLock<std::sync::Mutex<Option<(isize, i32, i32, i32)>>> = std::sync::OnceLock::new(); // (parent, x, y, max_h)
static __UI_FONTS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<i32, isize>>> = std::sync::OnceLock::new();

fn __ui_root() -> i64 { __ui_root_hwnd() as i64 }
fn __ui_set_render(f: extern "C" fn()) { *__UI_RENDER_FN.get_or_init(|| std::sync::Mutex::new(0)).lock().unwrap() = f as usize; }

fn __ui_bind(h: i64, comp: &str, field: &str) {
    let mut ws = __ui_ws();
    if let Some(wd) = ws.get_mut((h.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)) {
        wd.comp = comp.to_string();
        wd.bind_field = field.to_string();
    }
}
fn __ui_set_cb(h: i64, f: usize, cap: Option<Box<dyn std::any::Any + Send>>) {
    let mut ws = __ui_ws();
    if let Some(wd) = ws.get_mut((h.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)) {
        wd.cb_fn = f;
        wd.cap = cap;
    }
}
fn __ui_bindvals_drain(comp: &str) -> Vec<(String, String)> {
    let mut m = __UI_BINDVALS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new())).lock().unwrap();
    let keys: Vec<(String, String)> = m.keys().filter(|(c, _)| c == comp).cloned().collect();
    keys.into_iter().map(|(c, f)| { let v = m.remove(&(c.clone(), f.clone())).unwrap_or_default(); (f, v) }).collect()
}
fn __ui_set_font_h(h: i64, px: i64) {
    if __ui_headless() { return; }
    let ws = __ui_ws();
    let hwnd = match ws.get((h.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)) { Some(w) => w.hwnd, None => return };
    drop(ws);
    if hwnd == 0 { return; }
    let mut fonts = __UI_FONTS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new())).lock().unwrap();
    let f = *fonts.entry(px as i32).or_insert_with(|| unsafe {
        CreateFontW(-px as i32, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0, __wstr("Segoe UI\0").as_ptr())
    });
    drop(fonts);
    unsafe { SendMessageW(hwnd, 0x0030, f as usize, 1); } // WM_SETFONT
}
// 行布局: begin 记录 (parent, x, y); 子控件按类定宽横排; end 把父窗口 y 推进到行底
fn __ui_row_begin(parent: i64) {
    let py = { let ws = __ui_ws(); ws.get((parent.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)).map(|w| w.y).unwrap_or(8) };
    *__UI_ROWCTX.get_or_init(|| std::sync::Mutex::new(None)).lock().unwrap() = Some((parent as isize, 16, py, 0));
}
fn __ui_row_end() {
    let row = __UI_ROWCTX.get_or_init(|| std::sync::Mutex::new(None)).lock().unwrap().take();
    if let Some((parent, _x, y, max_h)) = row {
        let mut ws = __ui_ws();
        if let Some(p) = ws.get_mut((parent.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)) {
            p.y = y + max_h + 8;
        }
    }
}

fn __ui_rebuild() {
    // 毁掉根窗口全部子控件(index >= 1), 截断注册表(连带释放捕获 Box), 重跑渲染 thunk
    let root = __ui_root_hwnd();
    let mut ws = __ui_ws();
    let stale: Vec<isize> = ws.iter().skip(1).map(|w| w.hwnd).collect();
    ws.truncate(1);
    drop(ws);
    if !__ui_headless() {
        for h in stale { if h != 0 { unsafe { DestroyWindow(h); } } }
    }
    let f = *__UI_RENDER_FN.get_or_init(|| std::sync::Mutex::new(0)).lock().unwrap();
    if f != 0 {
        let f: extern "C" fn() = unsafe { std::mem::transmute(f) };
        f();
    }
    let _ = root;
}

extern "system" fn __ui_wndproc(h: isize, m: u32, w: usize, l: isize) -> isize {
    const WM_DESTROY: u32 = 0x0002;
    const WM_COMMAND: u32 = 0x0111;
    const WM_USER_REBUILD: u32 = 0x0400 + 7;
    if m == WM_DESTROY { unsafe { PostQuitMessage(0); } return 0; }
    if m == WM_USER_REBUILD { __ui_rebuild(); return 0; }
    if m == WM_COMMAND && (w >> 16) == 0 {
        // bind 同步: 所有已登记 bind 的 EDIT 文本 → bindvals(回调体序言 drain 到状态)
        {
            let mut ws = __ui_ws();
            let mut binds: Vec<(isize, String, String)> = Vec::new();
            for wd in ws.iter() {
                if wd.kind == __UIK_INPUT && wd.hwnd != 0 && !wd.bind_field.is_empty() {
                    binds.push((wd.hwnd, wd.comp.clone(), wd.bind_field.clone()));
                }
            }
            drop(ws);
            let mut m2 = __UI_BINDVALS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new())).lock().unwrap();
            for (bh, comp, field) in binds {
                let mut buf = [0u16; 1024];
                let n = unsafe { GetWindowTextW(bh, buf.as_mut_ptr(), 1024) };
                m2.insert((comp, field), String::from_utf16_lossy(&buf[..n.max(0) as usize]));
            }
        }
        // 派发: 先 M7-R2 hwnd->cb_fn(带捕获), 再 M7-R1 名称注册表(锁先释放防重入)
        let disp = {
            let mut widgets = __ui_ws();
            widgets.iter_mut().find(|wd| wd.kind == __UIK_BUTTON && wd.hwnd == l).map(|wd| (wd.cb_fn, wd.cb.clone(), wd.cap.take()))
        };
        if let Some((faddr, name, cap)) = disp {
            if faddr != 0 {
                let raw = cap.map(|b| Box::into_raw(b) as *mut u8 as usize).unwrap_or(0);
                let f: extern "C" fn(usize) = unsafe { std::mem::transmute(faddr) };
                f(raw);
            } else if !name.is_empty() {
                let fa = __ui_cbs().iter().find(|(n, _)| *n == name).map(|(_, a)| *a);
                if let Some(a) = fa {
                    let f: extern "C" fn() = unsafe { std::mem::transmute(a) };
                    f();
                }
            }
        }
    }
    unsafe { DefWindowProcW(h, m, w, l) }
}

fn __ui_window_new(title: &str, w: i64, h: i64) -> i64 {
    let headless = __ui_headless();
    let mut hwnd: isize = 0;
    let mut cw: i32 = 0;
    if !headless {
        unsafe {
            static REG: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            if REG.get().is_none() {
                let cls = __wstr("aine_window");
                let wc = __WndClassW {
                    style: 0, proc_: __ui_wndproc as usize, cls_extra: 0, wnd_extra: 0,
                    inst: 0, icon: 0, cursor: 0, brush: 5, menu: std::ptr::null(),
                    class: cls.as_ptr(), icon_sm: 0,
                };
                RegisterClassW(&wc);
                REG.set(()).ok();
            }
            let t = __wstr(title);
            // x/y = CW_USEDEFAULT(i32::MIN); WS_OVERLAPPEDWINDOW|WS_VISIBLE
            hwnd = CreateWindowExW(0, __wstr("aine_window").as_ptr(), t.as_ptr(),
                0x00CF0000u32 | 0x10000000u32, (-2147483648i32), 0, w as i32, h as i32,
                0, 0, 0, 0);
            let mut r = __RectW { l: 0, t: 0, r: 0, b: 0 };
            GetClientRect(hwnd, &mut r);
            cw = r.r - r.l;
            ShowWindow(hwnd, 5);
        }
    }
    let mut ws = __ui_ws();
    ws.push(__UiWidget { kind: __UIK_WINDOW, hwnd, cb: String::new(), items: Vec::new(), sel: -1, y: 8, cw, text: title.to_string(),
        cb_fn: 0, cap: None, comp: String::new(), bind_field: String::new() });
    ws.len() as i64
}

// 行内控件默认宽(按类): 行布局时 x 游标推进用
fn __ui_row_width(kind: u8) -> i32 {
    match kind { __UIK_TEXT => 200, __UIK_INPUT => 180, __UIK_BUTTON => 120, _ => 240 }
}

fn __ui_add_child(kind: u8, parent: i64, cb: String, h: i32) -> i64 {
    let mut ws = __ui_ws();
    let pidx = (parent.max(1) as usize).checked_sub(1).unwrap_or(0);
    let (phwnd, py, pcw) = match ws.get(pidx) {
        Some(p) => (p.hwnd, p.y, p.cw),
        None => (0, 8, 0),
    };
    // 行布局模式: x 游标横排 + 类定宽; 否则纵向流(父宽铺满)
    let row = *__UI_ROWCTX.get_or_init(|| std::sync::Mutex::new(None)).lock().unwrap();
    let (x, w, y) = match row {
        // 句柄空间比较: row ctx 存的 parent 是调用方传入的注册表句柄(非 Win32 hwnd)
        Some((rp, rx, ry, _mh)) if rp == parent as isize => {
            let rw = __ui_row_width(kind);
            (rx, rw, ry)
        }
        _ => (16i32, (pcw - 32).max(80), py),
    };
    let headless = __ui_headless();
    let mut hwnd: isize = 0;
    if !headless && phwnd != 0 {
        unsafe {
            let (cls, text, style): (&str, &str, u32) = match kind {
                __UIK_TEXT => ("STATIC", "", 0),
                __UIK_INPUT => ("EDIT", "", 0x00800000),          // WS_BORDER
                __UIK_BUTTON => ("BUTTON", "", 0),
                _ => ("LISTBOX", "", 0x00800000 | 0x0001),        // WS_BORDER|LBS_NOTIFY
            };
            let c = __wstr(cls);
            let t = __wstr(text);
            // WS_CHILD|WS_VISIBLE
            hwnd = CreateWindowExW(0, c.as_ptr(), t.as_ptr(), style | 0x40000000u32 | 0x10000000u32,
                x, y, w, h, phwnd, 0, 0, 0);
            // 默认 GUI 字体(否则控件回落到粗体 System 位图字体)
            SendMessageW(hwnd, 0x0030, GetStockObject(17) as usize, 1); // WM_SETFONT DEFAULT_GUI_FONT
        }
    }
    if let Some((rp, rx, ry, mh)) = row {
        if rp == parent as isize {
            *__UI_ROWCTX.get_or_init(|| std::sync::Mutex::new(None)).lock().unwrap() = Some((rp, rx + w + 8, ry, mh.max(h)));
        } else if let Some(p) = ws.get_mut(pidx) { p.y = y + h + 8; }
    } else if let Some(p) = ws.get_mut(pidx) { p.y = y + h + 8; }
    ws.push(__UiWidget { kind, hwnd, cb, items: Vec::new(), sel: -1, y: 8, cw: 0, text: String::new(),
        cb_fn: 0, cap: None, comp: String::new(), bind_field: String::new() });
    ws.len() as i64
}

fn __ui_text_new(parent: i64, text: &str) -> i64 {
    let hd = __ui_add_child(__UIK_TEXT, parent, String::new(), 26);
    let mut ws = __ui_ws();
    if let Some(wd) = ws.get_mut((hd as usize).checked_sub(1).unwrap_or(usize::MAX)) {
        wd.text = text.to_string();
        if !__ui_headless() && wd.hwnd != 0 {
            let t = __wstr(text);
            unsafe { SetWindowTextW(wd.hwnd, t.as_ptr()); }
        }
    }
    hd
}

fn __ui_input_new(parent: i64, _placeholder: &str) -> i64 { __ui_add_child(__UIK_INPUT, parent, String::new(), 28) }
// SD-16b: TextInput(type = number) → ES_NUMBER 样式
fn __ui_input_new_ex(parent: i64, _placeholder: &str, numeric: bool) -> i64 {
    let hd = __ui_add_child(__UIK_INPUT, parent, String::new(), 28);
    if numeric && !__ui_headless() {
        // ES_NUMBER 需创建期样式 — 用 SetWindowLongPtrW 补挂 GWL_STYLE
        let ws = __ui_ws();
        if let Some(wd) = ws.get((hd as usize).checked_sub(1).unwrap_or(usize::MAX)) {
            if wd.hwnd != 0 {
                unsafe {
                    let gw = GetWindowLongPtrW(wd.hwnd, -16); // GWL_STYLE
                    SetWindowLongPtrW(wd.hwnd, -16, gw | 0x2000); // ES_NUMBER
                }
            }
        }
    }
    hd
}
fn __ui_button_new(parent: i64, label: &str, cb: &str) -> i64 {
    let hd = __ui_add_child(__UIK_BUTTON, parent, cb.to_string(), 32);
    if !__ui_headless() {
        let ws = __ui_ws();
        if let Some(wd) = ws.get((hd as usize) - 1) {
            if wd.hwnd != 0 {
                let t = __wstr(label);
                unsafe { SetWindowTextW(wd.hwnd, t.as_ptr()); }
            }
        }
    }
    hd
}
fn __ui_listbox_new(parent: i64) -> i64 { __ui_add_child(__UIK_LIST, parent, String::new(), 130) }

fn __ui_get_text(h: i64) -> String {
    let ws = __ui_ws();
    match ws.get((h.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)) {
        Some(wd) => {
            if !__ui_headless() && wd.hwnd != 0 {
                let mut buf = [0u16; 1024];
                let n = unsafe { GetWindowTextW(wd.hwnd, buf.as_mut_ptr(), 1024) };
                String::from_utf16_lossy(&buf[..n.max(0) as usize])
            } else {
                wd.text.clone()
            }
        }
        None => { eprintln!("[ui] 无效句柄 {}", h); String::new() }
    }
}
fn __ui_set_text(h: i64, s: &str) {
    let mut ws = __ui_ws();
    if let Some(wd) = ws.get_mut((h.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)) {
        wd.text = s.to_string();
        if !__ui_headless() && wd.hwnd != 0 {
            let t = __wstr(s);
            unsafe { SetWindowTextW(wd.hwnd, t.as_ptr()); }
        }
    } else {
        eprintln!("[ui] 无效句柄 {}", h);
    }
}
fn __ui_listbox_add(h: i64, s: &str) {
    let mut ws = __ui_ws();
    if let Some(wd) = ws.get_mut((h.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)) {
        if !__ui_headless() && wd.hwnd != 0 {
            let t = __wstr(s);
            unsafe { SendMessageW(wd.hwnd, 0x0180, 0, t.as_ptr() as isize); } // LB_ADDSTRING
        }
        wd.items.push(s.to_string());
    } else {
        eprintln!("[ui] 无效句柄 {}", h);
    }
}
fn __ui_listbox_clear(h: i64) {
    let mut ws = __ui_ws();
    if let Some(wd) = ws.get_mut((h.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)) {
        if !__ui_headless() && wd.hwnd != 0 {
            unsafe { SendMessageW(wd.hwnd, 0x0184, 0, 0); } // LB_RESETCONTENT
        }
        wd.items.clear();
        wd.sel = -1;
    }
}
fn __ui_listbox_selected(h: i64) -> i64 {
    let mut ws = __ui_ws();
    match ws.get_mut((h.max(1) as usize).checked_sub(1).unwrap_or(usize::MAX)) {
        Some(wd) => {
            if !__ui_headless() && wd.hwnd != 0 {
                let sel = unsafe { SendMessageW(wd.hwnd, 0x0188, 0, 0) } as i64; // LB_GETCURSEL
                wd.sel = sel as i32;
                sel
            } else {
                wd.sel as i64
            }
        }
        None => { eprintln!("[ui] 无效句柄 {}", h); -1 }
    }
}
fn __ui_on(name: &str, f: extern "C" fn()) {
    let mut cbs = __ui_cbs();
    if !cbs.iter().any(|(n, _)| n == name) {
        cbs.push((name.to_string(), f as usize));
    }
}

// ===== SD-16b: db 内建模块(JSONL 行存储, 镜像解释器 call_db_method) =====
// 路径语义与解释器 db_path() 一致: 恒 "account.db"
fn __db_init(_p: &str) -> Result<(), String> {
    match std::fs::OpenOptions::new().append(true).create(true).open("account.db") {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("db.insert: {}", e)),
    }
}
fn __db_insert(table: &str, fields_json: &str) -> Result<(), String> {
    let line = format!("{{\"__table\":\"{}\",{}}}\n", table, fields_json);
    match std::fs::OpenOptions::new().append(true).create(true).open("account.db") {
        Ok(mut f) => std::io::Write::write_all(&mut f, line.as_bytes())
            .map_err(|e| format!("db.insert: {}", e)),
        Err(e) => Err(format!("db.insert: {}", e)),
    }
}
// 行扫描: "key":value 对(值带引号去引号), 镜像解释器 db_parse_row
fn __db_parse_row(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b = line.as_bytes();
    let n = b.len();
    let mut i = 0usize;
    while i < n {
        if b[i] != b'"' { i += 1; continue; }
        let ks = i + 1;
        let mut ke = ks;
        while ke < n && b[ke] != b'"' { ke += 1; }
        let key = line[ks..ke].to_string();
        i = ke + 1;
        while i < n && (b[i] == b' ' || b[i] == b':') { i += 1; }
        let (vs, ve, adv) = if i < n && b[i] == b'"' {
            let s0 = i + 1;
            let mut j = s0;
            while j < n && b[j] != b'"' { j += 1; }
            (s0, j, j + 1 - i)
        } else {
            let s0 = i;
            let mut j = i;
            while j < n && b[j] != b',' && b[j] != b'}' { j += 1; }
            (s0, j, j - i)
        };
        let val = line[vs..ve].to_string();
        out.push((key, val));
        i += adv;
        while i < n && b[i] != b',' { if b[i] == b'}' { break; } i += 1; }
        if i < n && b[i] == b',' { i += 1; }
    }
    out
}
// SQL 子集: SELECT * FROM <t> [ORDER BY <col> [DESC]] — 镜像解释器 db_parse_sql
fn __db_parse_sql(sql: &str) -> (String, Option<String>, bool) {
    let mut table = String::new();
    let mut order_col = None;
    let mut desc = false;
    let upper = sql.to_uppercase();
    if let Some(fi) = upper.find("FROM ") {
        let rest = &sql[fi + 5..];
        let mut t = String::new();
        for c in rest.chars() { if c.is_whitespace() { break; } t.push(c); }
        table = t;
    }
    if let Some(oi) = upper.find("ORDER BY ") {
        let rest = &sql[oi + 9..];
        let mut col = String::new();
        for c in rest.chars() { if c.is_whitespace() { break; } col.push(c); }
        order_col = Some(col);
        desc = upper[oi..].contains("DESC");
    }
    (table, order_col, desc)
}
fn __db_query(sql: &str) -> Result<Vec<__Map<String>>, String> {
    let (table, order_col, desc) = __db_parse_sql(sql);
    let content = std::fs::read_to_string("account.db").unwrap_or_default();
    let mut rows: Vec<Vec<(String, String)>> = Vec::new();
    for line in content.lines() {
        if line.trim().is_empty() { continue; }
        let row = __db_parse_row(line);
        let t = row.iter().find(|(k, _)| k == "__table").map(|(_, v)| v.clone()).unwrap_or_default();
        if t == table { rows.push(row); }
    }
    if let Some(col) = order_col {
        rows.sort_by(|a, b| {
            let av = a.iter().find(|(k, _)| k == &col).map(|(_, v)| v.clone()).unwrap_or_default();
            let bv = b.iter().find(|(k, _)| k == &col).map(|(_, v)| v.clone()).unwrap_or_default();
            let ord = av.cmp(&bv);
            if desc { ord.reverse() } else { ord }
        });
    }
    let mut maps = Vec::new();
    for row in rows {
        let mut m = __Map::new();
        for (k, v) in row {
            if k != "__table" { m.insert(k, v); }
        }
        maps.push(m);
    }
    Ok(maps)
}
fn __db_delete(table: &str, id: &str) -> Result<(), String> {
    let content = std::fs::read_to_string("account.db").unwrap_or_default();
    let mut kept = String::new();
    for line in content.lines() {
        if line.trim().is_empty() { continue; }
        let row = __db_parse_row(line);
        let t = row.iter().find(|(k, _)| k == "__table").map(|(_, v)| v.clone()).unwrap_or_default();
        let rid = row.iter().find(|(k, _)| k == "id").map(|(_, v)| v.clone()).unwrap_or_default();
        if !(t == table && rid == id) {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    let _ = std::fs::write("account.db", kept);
    Ok(())
}
fn __ui_rerender() {
    if __ui_headless() { return; }
    unsafe { PostMessageW(*__UI_ROOT_WIN.get_or_init(|| std::sync::Mutex::new(0)).lock().unwrap(), 0x0400 + 7, 0, 0); }
}

// ===== SD-17: http 内建模块(std::net, 零外部依赖) =====
// 镜像解释器 http_get: HTTP/1.0 连接关闭即响应尾, 状态行含 200 否则 Err
fn __http_get(url: &str) -> Result<String, String> {
    use std::io::{Read, Write};
    let rest = url.strip_prefix("http://").ok_or_else(|| "仅支持 http:// URL".to_string())?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.find(':') {
        Some(i) => (&hostport[..i], hostport[i + 1..].parse::<u16>().unwrap_or(80)),
        None => (hostport, 80),
    };
    let addr = format!("{}:{}", host, port);
    let mut stream = std::net::TcpStream::connect(&addr).map_err(|e| format!("连接失败 {}: {}", addr, e))?;
    let req = format!("GET {} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n", path, host);
    stream.write_all(req.as_bytes()).map_err(|e| format!("发送失败: {}", e))?;
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).map_err(|e| format!("读取失败: {}", e))?;
    let text = String::from_utf8_lossy(&resp).into_owned();
    let status = text.lines().next().unwrap_or("").to_string();
    if !status.contains("200") {
        return Err(format!("HTTP {}", status));
    }
    match text.find("\r\n\r\n") {
        Some(i) => Ok(text[i + 4..].to_string()),
        None => Ok(text),
    }
}

// ===== SD-17: go{} 真线程(detached spawn + main 退出 join) =====
// 编译产物语义: go{} = 派生线程, 语句顺序非确定(与解释器顺序执行已登记分歧);
// 捕获 = 快照(发射器预克隆元组 + move 闭包解构), 外部变量不受线程影响。
// UI 回调体内的 go{} 保持同步块(extern "C" fn 内派生不安全)。
static __GO_HANDLES: std::sync::OnceLock<std::sync::Mutex<Vec<std::thread::JoinHandle<()>>>> = std::sync::OnceLock::new();
fn __go_spawn(f: Box<dyn FnOnce() + Send>) {
    __GO_HANDLES
        .get_or_init(|| std::sync::Mutex::new(Vec::new()))
        .lock()
        .unwrap()
        .push(std::thread::spawn(move || f()));
}
fn __go_join_all() {
    let mut m = match __GO_HANDLES.get_or_init(|| std::sync::Mutex::new(Vec::new())).lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    for h in m.drain(..) {
        let _ = h.join();
    }
}
fn __ui_run() {
    if __ui_headless() { return; }
    unsafe {
        let mut msg = __MsgW { hwnd: 0, message: 0, wparam: 0, lparam: 0, time: 0, ptx: 0, pty: 0 };
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
"#;

#[derive(Clone, PartialEq, Debug)]
pub enum RTy {
    I64,
    F64,
    Bool,
    Str,
    Vec(Box<RTy>),
    Map(Box<RTy>),
    Opt(Box<RTy>),
    Res(Box<RTy>, Box<RTy>),
    Named(String),
    /// 递归类型的 Rust 侧指针包装(Box<T>) — 宿主语义里它就是 T 本身
    BoxedT(Box<RTy>),
    /// 统一函数型 fn(A,B)->R (fn 指针; fn item 调用位自动强转)
    FnPtr(Vec<RTy>, Box<RTy>),
    Unit,
    Unknown,
}

impl RTy {
    fn rust_str(&self) -> String {
        match self {
            RTy::I64 => "i64".into(),
            RTy::F64 => "f64".into(),
            RTy::Bool => "bool".into(),
            RTy::Str => "String".into(),
            RTy::Vec(t) => format!("Vec<{}>", t.rust_str()),
            RTy::Map(v) => format!("__Map<{}>", v.rust_str()),
            RTy::Opt(t) => format!("Option<{}>", t.rust_str()),
            RTy::Res(a, b) => format!("Result<{}, {}>", a.rust_str(), b.rust_str()),
            RTy::Named(n) => n.clone(),
            RTy::BoxedT(t) => format!("Box<{}>", t.rust_str()),
            RTy::FnPtr(ps, r) => format!("fn({}) -> {}", ps.iter().map(|p| p.rust_str()).collect::<Vec<_>>().join(", "), r.rust_str()),
            RTy::Unit => "()".into(),
            RTy::Unknown => "_".into(),
        }
    }
    fn is_container(&self) -> bool {
        matches!(self, RTy::Vec(_) | RTy::Map(_))
    }
    // 剥掉 BoxedT 包装(宿主语义: Boxed 值就是 T 值)
    fn unboxed(&self) -> RTy {
        match self {
            RTy::BoxedT(t) => (**t).clone(),
            other => other.clone(),
        }
    }
}

fn esc_name(n: &str) -> String {
    const RUST_KW: &[&str] = &[
        "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn",
        "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
        "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
        "unsafe", "use", "where", "while", "async", "await", "dyn", "abstract", "become",
        "box", "do", "final", "macro", "override", "priv", "typeof", "unsized", "virtual",
        "yield", "try", "gen",
    ];
    if RUST_KW.contains(&n) { format!("{}_", n) } else { n.to_string() }
}

fn rust_str_lit(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn default_value(t: &RTy) -> String {
    match t {
        RTy::I64 => "0".into(),
        RTy::F64 => "0.0".into(),
        RTy::Bool => "false".into(),
        RTy::Str => "String::new()".into(),
        RTy::Vec(_) => "Vec::new()".into(),
        RTy::Map(_) => "__Map::new()".into(),
        RTy::Opt(_) => "None".into(),
        RTy::Res(a, _) => format!("Ok({})", default_value(a)),
        RTy::Named(n) => format!("{}::default()", n),
        _ => "()".into(),
    }
}

struct Emitter {
    fns: StdMap<String, Vec<RTy>>,
    fn_ret: StdMap<String, RTy>,
    structs: StdMap<String, Vec<(String, RTy)>>,
    enums: StdMap<String, Vec<(String, usize)>>,
    variant_types: StdMap<String, Vec<RTy>>,
    /// 递归直边: owner 类型 -> 需 Box 的目标类型名集合
    boxed_edges: StdMap<String, Vec<String>>,
    /// @global 注册表: 名 -> 具体类型
    globals: StdMap<String, RTy>,
    /// @global 定义暂存(两遍: 先全签名,再推全局类型)
    global_defs: Vec<crate::ast::GlobalStateDef>,
    /// 模式解构临时绑定计数
    tmp_n: usize,
    /// 异构 Map(W54-b): 检测到混装的未注解 Map 变量名 -> 发射为 __Map<__Val>
    dyn_maps: Vec<String>,
    /// SD-16: ui{} 块引用的回调名(Button 第二参) — 顶层 __cb_* 包装发射用
    ui_cbs: Vec<String>,
    /// SD-16: ui 块内控件临时变量计数(每 UiOp 复位)
    ui_n: usize,
    /// SD-16b: 项级组件表(name -> def)
    components: Vec<crate::ast::UiDef>,
    /// SD-16b: 匿名回调站点计数(每组件复位)
    ui_site_n: usize,
    /// SD-16b: 当前发射体(渲染 thunk/回调)的状态字段名 — assign 目标加 * 解引用
    ui_st_fields: Vec<String>,
    /// SD-16b: 当前组件名(None = 语句级 ui{} 形态)
    ui_comp: Option<String>,
    /// SD-16b: 待发射匿名回调(渲染块遍历时收集, 顶层统一发射)
    ui_pending_cbs: Vec<UiPendingCb>,
    /// SD-16b: db.insert 引用的 struct 名(序列化器按需发放)
    db_json_targets: Vec<String>,
    loop_depth: usize,
    vars: Vec<(String, RTy)>,
    cur_ret: RTy,
    cur_is_main: bool,
}

/// SD-16b: 匿名按钮回调(尾随块)待发射项
struct UiPendingCb {
    name: String,                  // __cb_<comp>_s<site>
    cap_name: Option<String>,      // __Cap_<...> 捕获结构名(无捕获 = None)
    cap_fields: Vec<(String, RTy)>,
    body: crate::ast::Block,
    comp: String,
}

impl Emitter {
    fn new() -> Self {
        Emitter {
            fns: StdMap::new(),
            fn_ret: StdMap::new(),
            structs: StdMap::new(),
            enums: StdMap::new(),
            variant_types: StdMap::new(),
            boxed_edges: StdMap::new(),
            globals: StdMap::new(),
            global_defs: Vec::new(),
            tmp_n: 0,
            dyn_maps: Vec::new(),
            ui_cbs: Vec::new(),
            ui_n: 0,
            components: Vec::new(),
            ui_site_n: 0,
            ui_st_fields: Vec::new(),
            ui_comp: None,
            ui_pending_cbs: Vec::new(),
            db_json_targets: Vec::new(),
            loop_depth: 0,
            vars: Vec::new(),
            cur_ret: RTy::Unit,
            cur_is_main: false,
        }
    }

    fn collect(&mut self, p: &Program) {
        // 三遍式: ①登记全量类型名字宇宙(占位) → ②填字段/载荷真型(ty_of 需完整宇宙,
        // module 展开后的前向引用才不被未知 Named→Str 误判) → ③fn 签名与全局
        for item in &p.items {
            match item {
                Item::Struct(sd) => { self.structs.insert(sd.name.clone(), Vec::new()); }
                Item::Enum(ed) => {
                    let vs: Vec<(String, usize)> = ed.variants.iter().map(|v| (v.name.clone(), v.payload.len())).collect();
                    self.enums.insert(ed.name.clone(), vs);
                }
                Item::Ui(u) => { self.components.push(u.clone()); }
                _ => {}
            }
        }
        for item in &p.items {
            match item {
                Item::Struct(sd) => {
                    let fields: Vec<(String, RTy)> = sd.fields.iter().map(|f| (f.name.clone(), self.ty_of(&f.ty))).collect();
                    self.structs.insert(sd.name.clone(), fields);
                }
                Item::Enum(ed) => {
                    for v in &ed.variants {
                        let pts: Vec<RTy> = v.payload.iter().map(|t| self.ty_of(t)).collect();
                        self.variant_types.insert(v.name.clone(), pts);
                    }
                }
                _ => {}
            }
        }
        for item in &p.items {
            match item {
                Item::Fn(f) => {
                    let pts: Vec<RTy> = f.sig.params.iter().map(|p| self.ty_of_opt(&p.ty)).collect();
                    let ret = f.sig.ret.as_ref().map(|t| self.ty_of(t)).unwrap_or(RTy::Unit);
                    self.fns.insert(f.sig.name.clone(), pts);
                    self.fn_ret.insert(f.sig.name.clone(), ret);
                }
                Item::GlobalState(g) => {
                    self.global_defs.push(g.clone());
                }
                _ => {}
            }
        }
        self.detect_recursive();
    }
    /// 直边递归检测: Vec/Map 后面的载荷不算边(堆间接); Option 直传算边
    fn detect_recursive(&mut self) {
        let mut edges: Vec<(String, String)> = Vec::new();
        for (sn, fields) in &self.structs {
            for (_fn2, ft) in fields {
                if let RTy::Named(n) = ft { edges.push((sn.clone(), n.clone())); }
            }
        }
        for (en, vs) in &self.enums {
            for (vn, _ar) in vs {
                if let Some(pts) = self.variant_types.get(vn) {
                    for pt in pts {
                        let mut tgt = pt;
                        while let RTy::Opt(t) = tgt { tgt = t; }
                        if let RTy::Named(n) = tgt { edges.push((en.clone(), n.clone())); }
                    }
                }
            }
        }
        // 可达性(直接边) — 只有自己能回到自己的类型在环上
        let mut names: Vec<String> = Vec::new();
        for (sn, _f) in &self.structs { names.push(sn.clone()); }
        for (en, _v) in &self.enums { names.push(en.clone()); }
        let reaches = |from: &str, to: &str| -> bool {
            // BFS
            let mut seen: Vec<String> = Vec::new();
            let mut work: Vec<String> = vec![from.to_string()];
            while let Some(cur) = work.pop() {
                if cur == to && cur != from { return true; }
                if seen.contains(&cur) { continue; }
                seen.push(cur.clone());
                for (a, b) in &edges {
                    if *a == cur { work.push(b.clone()); }
                }
            }
            // from == to 的自环检查: 从 from 出发能否回到 from
            let mut seen2: Vec<String> = Vec::new();
            let mut work2: Vec<String> = Vec::new();
            for (a, b) in &edges { if *a == from { work2.push(b.clone()); } }
            while let Some(cur) = work2.pop() {
                if *cur == *from { return true; }
                if seen2.contains(&cur) { continue; }
                seen2.push(cur.clone());
                for (a, b) in &edges {
                    if *a == cur { work2.push(b.clone()); }
                }
            }
            false
        };
        let mut boxed: Vec<(String, String)> = Vec::new();
        // 同环判定: a↔b 双向可达才 box(Stmt->Expr 单向不 box,Expr 的有限性靠自环 box 保证)
        for (a, b) in &edges {
            if reaches(a, b) && reaches(b, a) { boxed.push((a.clone(), b.clone())); }
        }
        for (a, b) in boxed {
            self.boxed_edges.entry(a).or_default().push(b);
        }
    }
    fn is_boxed_edge(&self, owner: &str, target: &str) -> bool {
        self.boxed_edges.get(owner).map(|v| v.iter().any(|x| x == target)).unwrap_or(false)
    }

    fn ty_of(&self, t: &Type) -> RTy {
        match t {
            Type::Path(p) => {
                let name = p.segments.join("::");
                if let Some(g) = p.generics.first() {
                    let inner: Vec<RTy> = g.iter().map(|t| self.ty_of(t)).collect();
                    return match name.as_str() {
                        "Vec" => RTy::Vec(Box::new(inner.into_iter().next().unwrap_or(RTy::Unknown))),
                        "Map" => RTy::Map(Box::new(inner.get(1).cloned().unwrap_or(RTy::Unknown))),
                        "Option" => RTy::Opt(Box::new(inner.into_iter().next().unwrap_or(RTy::Unknown))),
                        "Result" => RTy::Res(
                            Box::new(inner.get(0).cloned().unwrap_or(RTy::Unit)),
                            Box::new(inner.get(1).cloned().unwrap_or(RTy::Unit)),
                        ),
                        _ => RTy::Named(name),
                    };
                }
                match name.as_str() {
                    "i32" | "i64" | "u8" | "u16" | "u32" | "u64" | "usize" => RTy::I64,
                    "f32" | "f64" => RTy::F64,
                    "bool" => RTy::Bool,
                    "char" | "String" => RTy::Str,
                    // SD-16b: 未定义类型(UNKNOWN_TYPE 警告级, 如例子里的 AppError)
                    // 映射为 String 使产物可编译 — 解释器侧本就是动态值。
                    // collect 的预扫描保证 structs/enums 已含全量类型宇宙(含 module 展开)
                    _ => {
                        if self.structs.contains_key(&name) || self.enums.contains_key(&name) {
                            RTy::Named(name)
                        } else {
                            RTy::Str
                        }
                    }
                }
            }
            Type::Ref { ty, .. } => self.ty_of(ty),
            Type::Tuple(ts) => {
                if ts.is_empty() { RTy::Unit } else { self.ty_of(&ts[0]) }
            }
            Type::Fn { params, ret } => RTy::FnPtr(
                params.iter().map(|t| self.ty_of(t)).collect(),
                Box::new(ret.as_ref().map(|t| self.ty_of(t)).unwrap_or(RTy::Unit)),
            ),
            Type::Infer => RTy::Unknown,
        }
    }

    fn ty_of_opt(&self, t: &Option<Type>) -> RTy {
        t.as_ref().map(|t| self.ty_of(t)).unwrap_or(RTy::Unknown)
    }

    fn var_ty(&self, name: &str) -> RTy {
        // 异构 Map 覆盖优先(扫描检测到的混装; Let 的 concrete 化注册会被它纠正)
        if self.dyn_maps.iter().any(|n| n == name) {
            return RTy::Map(Box::new(RTy::Named("__Val".into())));
        }
        for (n, t) in self.vars.iter().rev() {
            if n == name {
                return t.clone();
            }
        }
        if let Some(r) = self.fn_ret.get(name) {
            if !matches!(r, RTy::Unit) {
                return r.clone();
            }
        }
        // cli_args 注入全局: Vec<String>
        if name == "cli_args" { return RTy::Vec(Box::new(RTy::Str)); }
        // @global 回退(局部遮蔽全局)
        if let Some(t) = self.globals.get(name) {
            return t.clone();
        }
        RTy::Unknown
    }

    fn set_var(&mut self, name: &str, ty: RTy) {
        self.vars.push((name.to_string(), ty));
    }

    // 变体名反查: 变体名 -> (枚举名, 载荷数)
    fn variant_of(&self, name: &str) -> Option<(String, usize)> {
        for (en, vs) in &self.enums {
            for (vn, ar) in vs {
                if vn == name { return Some((en.clone(), *ar)); }
            }
        }
        None
    }

    // 裸标识符发射: cli_args 全局注入 + 零载荷变体作值
    fn is_dyn_val(t: &RTy) -> bool {
        matches!(t, RTy::Named(n) if n == "__Val")
    }

    fn ident_emit(&self, name: &str) -> String {
        if name == "cli_args" { return "__cli_args()".into(); }
        // @global: 经互斥守卫解引用位(读/写/方法变异/字段统一形态)
        if self.globals.contains_key(name) {
            return format!("(*__g_{}())", esc_name(name));
        }
        if let Some((en, ar)) = self.variant_of(name) {
            if ar == 0 { return format!("{}::{}", en, esc_name(name)); }
        }
        esc_name(name)
    }

    // 局部类型定型: 内层 Unknown 以 i64 具体化(Rust 拒绝 Result<_> 等占位)
    fn concrete(&self, t: &RTy) -> RTy {
        match t {
            RTy::Unknown => RTy::I64,
            RTy::Vec(v) => RTy::Vec(Box::new(self.concrete(v))),
            RTy::Opt(v) => RTy::Opt(Box::new(self.concrete(v))),
            RTy::Res(a, b) => RTy::Res(Box::new(self.concrete(a)), Box::new(self.concrete(b))),
            RTy::BoxedT(v) => RTy::BoxedT(Box::new(self.concrete(v))),
            other => other.clone(),
        }
    }

    // 内层 Unknown 检测(仅容器构造内部的占位;顶层 Unknown 不算)
    fn has_inner_unknown(t: &RTy) -> bool {
        match t {
            RTy::Unknown => true,
            RTy::Vec(v) | RTy::Opt(v) => Emitter::has_inner_unknown(v),
            RTy::Res(a, b) => Emitter::has_inner_unknown(a) || Emitter::has_inner_unknown(b),
            RTy::BoxedT(v) => Emitter::has_inner_unknown(v),
            RTy::FnPtr(ps, r) => ps.iter().any(|p| Emitter::has_inner_unknown(p)) || Emitter::has_inner_unknown(r),
            _ => false,
        }
    }

    fn clone_if_container(&mut self, e: &Expr, t: &RTy) -> String {
        let s = self.expr(e);
        if t.is_container() || matches!(t, RTy::Str) {
            if matches!(e, Expr::Ident { .. }) {
                return format!("{}.clone()", s);
            }
        }
        s
    }

    pub fn emit_program(&mut self, p: &Program) -> String {
        self.collect(p);
        let mut out = String::from(PRELUDE);
        out.push_str("\n// ---- 用户代码 ----\n");
        for item in &p.items {
            match item {
                Item::Struct(sd) => out.push_str(&self.emit_struct(sd)),
                Item::Enum(ed) => out.push_str(&self.emit_enum(ed)),
                _ => {}
            }
        }
        // SD-18: 用户类型 __Disp 全谱(可满足性门控) — print/f-string 用户值此前 E0599(mini24/26 首曝)
        out.push_str(&self.emit_disp_impls());
        // @global: 类型推断(签名已齐) -> 注册表 -> 访问器发射(W54-c)
        let defs = self.global_defs.clone();
        let mut g_acc = String::new();
        for g in &defs {
            let gt = match &g.ty {
                Some(t) => {
                    let t0 = self.ty_of(t);
                    self.concrete(&t0)
                }
                None => match &g.init {
                    Some(e) => {
                        let t0 = self.infer(e);
                        self.concrete(&t0)
                    }
                    None => RTy::Unit,
                },
            };
            self.globals.insert(g.name.clone(), gt.clone());
        }
        for g in &defs {
            let gt = self.globals.get(&g.name).cloned().unwrap_or(RTy::Unit);
            let n = esc_name(&g.name);
            let tstr = gt.rust_str();
            let init_s = match &g.init {
                Some(e) => {
                    let t0 = self.infer(e);
                    self.clone_if_container(e, &t0)
                }
                None => default_value(&gt),
            };
            g_acc.push_str("fn __g_");
            g_acc.push_str(&n);
            g_acc.push_str("() -> std::sync::MutexGuard<'static, ");
            g_acc.push_str(&tstr);
            g_acc.push_str("> {\n    static __S_");
            g_acc.push_str(&n);
            g_acc.push_str(": std::sync::OnceLock<std::sync::Mutex<");
            g_acc.push_str(&tstr);
            g_acc.push_str(">> = std::sync::OnceLock::new();\n    __S_");
            g_acc.push_str(&n);
            g_acc.push_str(".get_or_init(|| std::sync::Mutex::new(");
            g_acc.push_str(&init_s);
            g_acc.push_str(")).lock().unwrap()\n}\n\n");
        }
        out.push_str(&g_acc);
        for item in &p.items {
            match item {
                Item::Fn(f) => out.push_str(&self.emit_fn(f)),
                _ => {}
            }
        }
        // SD-16b: 项级组件(__St/访问器/sync/render thunk/comp 入口) — 遍历渲染块收集待发回调
        let comps = self.components.clone();
        for u in &comps {
            out.push_str(&self.emit_component(u));
        }
        // SD-16b: 匿名回调 fn(可能带捕获结构)
        let pend = std::mem::take(&mut self.ui_pending_cbs);
        for cb in &pend {
            out.push_str(&self.emit_pending_cb(cb));
        }
        // SD-16b: db.insert 的 struct 序列化器 — 仅对 db.insert 实参实际引用的 struct 发放
        // (放在组件/回调发射之后: db.insert 也出现在回调体里, 引用在遍历中登记)
        let structs = self.structs.clone();
        let targets = self.db_json_targets.clone();
        for (sn, fields) in &structs {
            if !targets.contains(sn) { continue; }
            out.push_str(&format!("fn __db_json_{}(v: &{}) -> String {{\n", sn, sn));
            out.push_str("    let mut __parts: Vec<String> = Vec::new();\n");
            for (fname, ft) in fields {
                match ft {
                    RTy::Str => out.push_str(&format!(
                        "    {{ let mut __e = String::new(); __json_str_escape(&v.{f}, &mut __e); __parts.push(format!(\"\\\"{f}\\\":\\\"{{}}\\\"\", __e)); }}\n",
                        f = esc_name(fname))),
                    RTy::F64 => out.push_str(&format!(
                        "    __parts.push(format!(\"\\\"{f}\\\":{{}}\", v.{f}));\n", f = esc_name(fname))),
                    RTy::Bool => out.push_str(&format!(
                        "    __parts.push(format!(\"\\\"{f}\\\":{{}}\", v.{f}));\n", f = esc_name(fname))),
                    RTy::I64 => out.push_str(&format!(
                        "    __parts.push(format!(\"\\\"{f}\\\":{{}}\", v.{f}));\n", f = esc_name(fname))),
                    _ => out.push_str(&format!(
                        "    __parts.push(format!(\"\\\"{f}\\\":\\\"{{:?}}\\\"\", v.{f}));\n", f = esc_name(fname))),
                }
            }
            out.push_str("    format!(\"{{{}}}\", __parts.join(\",\"))\n}\n\n");
        }
        // SD-16: ui{} 回调包装(extern "C" fn __cb_x() { x(); }) — 只为真实存在的零参 fn
        let mut seen: Vec<String> = Vec::new();
        let cbs = self.ui_cbs.clone();
        for n in &cbs {
            if seen.contains(n) { continue; }
            seen.push(n.clone());
            if !self.fns.contains_key(n) { continue; }
            out.push_str(&format!(
                "extern \"C\" fn __cb_{}() {{\n    {}();\n}}\n\n",
                esc_name(n),
                esc_name(n)
            ));
        }
        out
    }

    fn emit_struct(&self, sd: &StructDef) -> String {
        let mut s = format!("#[derive(Clone, PartialEq, Debug)]\nstruct {} {{\n", sd.name);
        for f in &sd.fields {
            let ft = self.ty_of(&f.ty);
            let ft = if matches!(ft, RTy::Unknown) { RTy::I64 } else { ft };
            s.push_str(&format!("    {}: {},\n", f.name, ft.rust_str()));
        }
        s.push_str("}\n\n");
        // impl Default: ::default() 构造位(alinterp Stmt::default 等)
        s.push_str(&format!("impl Default for {} {{\n    fn default() -> Self {{ {} {{\n", sd.name, sd.name));
        for f in &sd.fields {
            let ft = self.ty_of(&f.ty);
            s.push_str(&format!("            {}: {},\n", f.name, default_value(&ft)));
        }
        s.push_str("        }\n    }\n}\n\n");
        s
    }

    fn emit_enum(&self, ed: &EnumDef) -> String {
        let mut s = format!("#[derive(Clone, PartialEq, Debug)]\nenum {} {{\n", ed.name);
        for v in &ed.variants {
            if v.payload.is_empty() {
                s.push_str(&format!("    {},\n", v.name));
            } else {
                // 递归直边载荷: Box 间接(W54-a)
                let parts: Vec<String> = v.payload.iter().map(|t| {
                    let rt = self.ty_of(t);
                    match &rt {
                        RTy::Named(n) if self.is_boxed_edge(&ed.name, n) => format!("Box<{}>", n.clone()),
                        _ => rt.rust_str(),
                    }
                }).collect();
                s.push_str(&format!("    {}({}),\n", v.name, parts.join(", ")));
            }
        }
        s.push_str("}\n\n");
        // impl Default: 首变体 + 载荷默认值(Box 载荷槽需包装)
        let dparts: Vec<String> = ed.variants.first().map(|v0| {
            v0.payload.iter().map(|t| {
                let rt = self.ty_of(t);
                match &rt {
                    RTy::Named(n2) if self.is_boxed_edge(&ed.name, n2) => format!("Box::new({})", default_value(&rt)),
                    RTy::BoxedT(_) => format!("Box::new({})", default_value(&rt)),
                    _ => default_value(&rt),
                }
            }).collect()
        }).unwrap_or_default();
        let dcall = match ed.variants.first() {
            Some(v0) if v0.payload.is_empty() => format!("{}::{}", ed.name, v0.name),
            Some(v0) => format!("{}::{}({})", ed.name, v0.name, dparts.join(", ")),
            None => format!("{}::EUnit", ed.name),
        };
        s.push_str(&format!("impl Default for {} {{\n    fn default() -> Self {{ {} }}\n}}\n\n", ed.name, dcall));
        s
    }

    /// __Disp 可满足性: 标量/String/容器(递归)/已注册用户类型(载荷全可) = 可;
    /// 函数型/未注册 Named(如注解谎言的自定义动态值枚举) = 不可(跳过 impl, 与现状一致零回归)
    fn disp_ok(&self, t: &RTy, visiting: &mut Vec<String>) -> bool {
        match t {
            RTy::I64 | RTy::F64 | RTy::Bool | RTy::Str | RTy::Unit => true,
            RTy::Vec(x) | RTy::Opt(x) | RTy::BoxedT(x) => self.disp_ok(x, visiting),
            RTy::Map(v) => self.disp_ok(v, visiting),
            RTy::Res(a, b) => self.disp_ok(a, visiting) && self.disp_ok(b, visiting),
            RTy::Named(n) => {
                if n.starts_with("Box<dyn") || n.contains("fn(") {
                    return false;
                }
                if self.structs.contains_key(n) || self.enums.contains_key(n) {
                    if visiting.contains(n) {
                        return true; // 递归直边: 值为树, 循环按可满足处理
                    }
                    visiting.push(n.clone());
                    let mut ok = true;
                    if let Some(fields) = self.structs.get(n) {
                        for (_, ft) in fields {
                            if !self.disp_ok(ft, visiting) {
                                ok = false;
                                break;
                            }
                        }
                    } else if let Some(vs) = self.enums.get(n) {
                        'v: for (vn, _pc) in vs {
                            if let Some(pts) = self.variant_types.get(vn) {
                                for pt in pts {
                                    if !self.disp_ok(pt, visiting) {
                                        ok = false;
                                        break 'v;
                                    }
                                }
                            }
                        }
                    }
                    visiting.pop();
                    ok
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// 用户类型 __Disp impl 生成(镜像宿主 Value::display 字节形态):
    /// 变体 `V(p1, p2)` / 无载荷裸名; 结构体 `N { f1: v1, f2: v2 }`。
    /// 键序排序(HashMap 无序, 差分要求字节确定)
    fn emit_disp_impls(&self) -> String {
        let mut out = String::new();
        let mut sns: Vec<String> = self.structs.keys().cloned().collect();
        sns.sort();
        for sn in sns {
            let fields = match self.structs.get(&sn) {
                Some(f) => f,
                None => continue,
            };
            let mut visiting: Vec<String> = Vec::new();
            if !fields.iter().all(|(_, ft)| self.disp_ok(ft, &mut visiting)) {
                continue;
            }
            let parts: Vec<String> = fields
                .iter()
                .map(|(fn_, ft)| format!("\"{}\".to_string() + \": \" + &{}", fn_, self.disp_field_expr("", ft, &format!("self.{}", fn_))))
                .collect();
            let vec_expr = if parts.is_empty() { "vec![\"\".to_string()]".to_string() } else { format!("vec![{}]", parts.join(", ")) };
            out.push_str(&format!(
                "impl __Disp for {0} {{\n    fn __disp(&self) -> String {{\n        \"{0} {{ \".to_string() + &({1}).join(\", \") + \" }}\"\n    }}\n}}\n\n",
                sn, vec_expr
            ));
        }
        let mut ens: Vec<String> = self.enums.keys().cloned().collect();
        ens.sort();
        for en in ens {
            let variants = match self.enums.get(&en) {
                Some(v) => v,
                None => continue,
            };
            let mut visiting: Vec<String> = Vec::new();
            let mut all_ok = true;
            for (vn, _pc) in variants {
                if let Some(pts) = self.variant_types.get(vn) {
                    for pt in pts {
                        if !self.disp_ok(pt, &mut visiting) {
                            all_ok = false;
                            break;
                        }
                    }
                }
                if !all_ok {
                    break;
                }
            }
            if !all_ok {
                continue;
            }
            let mut arms: Vec<String> = Vec::new();
            for (vn, pc) in variants {
                if *pc == 0 {
                    arms.push(format!("            {}::{} => \"{}\".to_string(),", en, vn, vn));
                } else if let Some(pts) = self.variant_types.get(vn) {
                    let binds: Vec<String> = (0..*pc).map(|i| format!("ref __p{}", i)).collect();
                    let dparts: Vec<String> = pts
                        .iter()
                        .enumerate()
                        .map(|(i, pt)| self.disp_field_expr(&en, pt, &format!("__p{}", i)))
                        .collect();
                    arms.push(format!(
                        "            {}::{}({}) => \"{}\".to_string() + \"(\" + &[{}].join(\", \") + \")\",",
                        en,
                        vn,
                        binds.join(", "),
                        vn,
                        dparts.join(", ")
                    ));
                }
            }
            arms.push("            _ => \"<enum>\".to_string(),".to_string());
            out.push_str(&format!(
                "impl __Disp for {} {{\n    fn __disp(&self) -> String {{\n        match self {{\n{}        }}\n    }}\n}}\n\n",
                en,
                arms.join("\n")
            ));
        }
        out
    }

    /// 载荷/字段显示表达式(递归直边 Box 槽解引用; 其余直接 __disp)
    fn disp_field_expr(&self, from: &str, t: &RTy, acc: &str) -> String {
        match t {
            RTy::Named(n) if self.is_boxed_edge(from, n) => format!("(**{}).__disp()", acc),
            RTy::BoxedT(_) => format!("(**{}).__disp()", acc),
            _ => format!("{}.__disp()", acc),
        }
    }

    fn emit_fn(&mut self, f: &FnDef) -> String {
        let name = esc_name(&f.sig.name);
        self.cur_is_main = f.sig.name == "main";
        self.cur_ret = f.sig.ret.as_ref().map(|t| self.ty_of(t)).unwrap_or(RTy::Unit);
        self.vars.clear();
        // W54-b: Map 值类型冲突预扫(混装未注解 Map -> __Map<__Val>)
        self.dyn_maps.clear();
        {
            // SD-18: 嵌套 map 变量预收集(let x = Map.new() 的名字集)
            // 扫描期变量表为空, infer(Ident)=Unknown — set 值为这类变量时按 Map(Unknown) 记型
            let mut mapnew_lets: Vec<String> = Vec::new();
            self.scan_mapnew_lets_block(&f.body, &mut mapnew_lets);
            let mut sets: Vec<(String, RTy)> = Vec::new();
            self.scan_map_sets_expr_with(&Expr::Block(Box::new(f.body.clone())), &mapnew_lets, &mut sets);
            let mut per: Vec<(String, Vec<RTy>)> = Vec::new();
            for (n, t) in sets {
                if matches!(t, RTy::Unknown) { continue; }
                match per.iter_mut().find(|(n2, _)| n2 == &n) {
                    Some((_, ts)) => ts.push(t),
                    None => per.push((n, vec![t])),
                }
            }
            for (n, ts) in per {
                let mut uniq: Vec<String> = Vec::new();
                for t in &ts { let d2 = t.rust_str(); if !uniq.contains(&d2) { uniq.push(d2); } }
                if uniq.len() >= 2 && !self.dyn_maps.contains(&n) { self.dyn_maps.push(n); }
            }
        }
        // W54-e: 被当函数调用的形参 -> Box<dyn Fn>(宿主: 形参注解可为谎言)
        let pnames: Vec<String> = f.sig.params.iter().map(|p| p.name.clone()).collect();
        let mut calls: Vec<(String, Vec<Expr>)> = Vec::new();
        self.scan_called_params_expr(&Expr::Block(Box::new(f.body.clone())), &pnames, &mut calls);
        let params: Vec<String> = f
            .sig
            .params
            .iter()
            .map(|p| {
                let t = { let t0 = self.ty_of_opt(&p.ty); if matches!(t0, RTy::Unknown) { RTy::I64 } else { t0 } };
                // 诚实函数型注解直用 fn 指针(fn item 调用位自动强转)
                if matches!(&t, RTy::FnPtr(_, _)) {
                    self.set_var(&p.name, t.clone());
                    return format!("mut {}: {}", esc_name(&p.name), t.rust_str());
                }
                // 谎言兜底仅对原始型注解生效(容器/枚举注解诚实, 恒按注解)
                let primitive_lie = matches!(t, RTy::I64 | RTy::F64 | RTy::Bool | RTy::Str);
                let call_hit = calls.iter().find(|(cn, _)| *cn == p.name).map(|(_, cargs)| cargs.clone());
                if primitive_lie && call_hit.is_some() {
                    let cargs = call_hit.unwrap();
                    // 首个调用位的实参类型 -> 动态 Fn 签名; 返回值取外层函数返回型
                    let ats: Vec<String> = cargs.iter().map(|a| {
                        let t0 = self.infer(a);
                        let t0 = if matches!(t0, RTy::Unknown) { RTy::I64 } else { t0.unboxed() };
                        t0.rust_str()
                    }).collect();
                    let ret_t = match &self.cur_ret { r if !matches!(r, RTy::Unit) => r.rust_str(), _ => "i64".to_string() };
                    let fty = format!("Box<dyn Fn({}) -> {}>", ats.join(", "), ret_t);
                    self.set_var(&p.name, RTy::Named(fty.clone()));
                    return format!("mut {}: {}", esc_name(&p.name), fty);
                }
                self.set_var(&p.name, t.clone());
                format!("mut {}: {}", esc_name(&p.name), t.rust_str())
            })
            .collect();
        let ret = match &f.sig.ret {
            Some(t) => {
                let rt = self.ty_of(t);
                let rt = if matches!(rt, RTy::Unknown) { RTy::I64 } else { rt };
                self.cur_ret = rt.clone();
                format!(" -> {}", rt.rust_str())
            }
            None => String::new(),
        };
        if f.sig.name == "main" && !matches!(self.cur_ret, RTy::Unit) {
            // 宿主 CLI 行为: main 返回值(如 Result)会被打印。
            // join 在尾值之前: 语句段 → join → 尾表达式为函数尾(此前 { 全体 } 包裹吞掉尾值
            // → 尾 match 型 main E0308, pkg_tool 首曝)。return 尾同提升, 保证 join 先于返回。
            let mut tail_te: Option<Expr> = f.body.tail.as_ref().map(|b| (**b).clone());
            let mut stmts_cut: Vec<Stmt> = f.body.stmts.clone();
            if tail_te.is_none() {
                if let Some(Stmt::Return(Some(rv))) = f.body.stmts.last() {
                    tail_te = Some((**rv).clone());
                    stmts_cut.pop();
                }
            }
            let body_only = Block { stmts: stmts_cut, tail: None, span: f.body.span };
            let mut out = format!("fn __aine_main(){} {{\n", ret);
            out.push_str(&self.block(&body_only, 1, BlockMode::FnBody));
            // 无尾且末句非 return: 补缺省尾(该分支提前 return, 走不到通用插入点)
            if f.body.tail.is_none() && !matches!(f.body.stmts.last(), Some(Stmt::Return(_))) {
                out.push_str("    return ");
                out.push_str(&default_value(&self.cur_ret));
                out.push_str(";\n");
            }
            // SD-17: go{} 真线程 — main 尾值求值前 join 全部派生线程
            out.push_str("    __go_join_all();\n");
            if let Some(te) = &tail_te {
                let tc = self.expr(te);
                out.push_str(&format!("    {}\n", tc));
            }
            out.push_str("}\n\n");
            // 宿主 CLI(SD-13 后): 非 Unit 返回值恒打印(落空也返回缺省值)
            out.push_str("fn main() {\n    println!(\"{}\", __aine_main().__disp());\n}\n\n");
            return out;
        }
        // SD-17: Unit main 的 join 收敛点(独立语句块包裹, 尾表达式无分号也不撞)
        if f.sig.name == "main" {
            let mut out = format!("fn main(){} {{\n    {{\n", ret);
            out.push_str(&self.block(&f.body, 2, BlockMode::FnBody));
            out.push_str("    }\n");
            out.push_str("    __go_join_all();\n}\n\n");
            return out;
        }
        let mut out = format!("fn {}({}){} {{\n", name, params.join(", "), ret);
        out.push_str(&self.block(&f.body, 1, BlockMode::FnBody));
        // 无尾即补缺省: return 先行的路径永不触达(不可达告警可接受), 落空路径对齐类型要求
        if !matches!(self.cur_ret, RTy::Unit)
            && f.body.tail.is_none()
            && !matches!(f.body.stmts.last(), Some(Stmt::Return(_)))
        {
            // 无尾且末句非 return: 补缺省尾(lift-return 形式的块尾已自带返回)
            out.push_str("    return ");
            out.push_str(&default_value(&self.cur_ret));
            out.push_str(";\n");
        }
        out.push_str("}\n\n");
        out
    }

    // 块尾模式: Stmt=语句位(恒分号) FnBody=函数体(cur_ret 决定) Expr=表达式位(infer 决定)
    fn block(&mut self, b: &Block, depth: usize, mode: BlockMode) -> String {
        let mut out = String::new();
        let ind = "    ".repeat(depth);
        // 尾部 return 语句提升: return X 作为块尾表达式(never)在语句/表达式位都合法
        let mut lifted_ret: Option<&Stmt> = None;
        let mut lifted_if: Option<&IfExpr> = None;
        let stmts: &[Stmt] = if b.tail.is_none() {
            match b.stmts.last() {
                Some(s @ Stmt::Return(_)) => {
                    lifted_ret = Some(s);
                    &b.stmts[..b.stmts.len() - 1]
                }
                Some(Stmt::If(i)) if mode == BlockMode::Expr => {
                    // 值位块尾的 if: 提升为 if 表达式(臂型统一需要)
                    lifted_if = Some(i);
                    &b.stmts[..b.stmts.len() - 1]
                }
                _ => &b.stmts[..],
            }
        } else {
            &b.stmts[..]
        };
        for st in stmts {
            out.push_str(&ind);
            out.push_str(&self.stmt(st, depth));
            out.push('\n');
        }
        if let Some(Stmt::Return(re)) = lifted_ret {
            out.push_str(&ind);
            match re {
                Some(e) => {
                    let t = self.infer(e);
                    let rs = if self.is_fresh_expr(e) {
                        self.clone_if_container(e, &t)
                    } else {
                        format!("{}.clone()", self.clone_if_container(e, &t))
                    };
                    out.push_str(&format!("return {}", rs));
                }
                None => out.push_str("return"),
            }
            out.push('\n');
        }
        if let Some(i) = lifted_if {
            out.push_str(&ind);
            out.push_str(&self.if_expr(i));
            out.push('\n');
        }
        if let Some(t) = &b.tail {
            out.push_str(&ind);
            // Stmt 位块尾的 match = 语句位 match(臂值归 (),防臂型不统一)
            let ts = match (&**t, mode) {
                (Expr::Match { scrutinee, arms, .. }, BlockMode::Stmt) => {
                    self.match_expr(scrutinee, arms, true)
                }
                _ => self.expr(t),
            };
            let semi = match mode {
                BlockMode::Stmt => true,
                BlockMode::FnBody => matches!(self.cur_ret, RTy::Unit),
                BlockMode::Expr => matches!(self.infer(t), RTy::Unit),
            };
            if semi {
                out.push_str(&format!("{};\n", ts));
            } else {
                // SD-16b: 声明非 Unit 但尾值为 Unit(如 main 尾 run_ui()) → 尾值丢弃 + 返回声明型缺省
                if mode == BlockMode::FnBody && matches!(self.infer(t), RTy::Unit) {
                    out.push_str(&format!("{};\n", ts));
                    out.push_str(&format!("{}return {}\n", ind, default_value(&self.cur_ret)));
                } else {
                    out.push_str(&ts);
                    out.push('\n');
                }
            }
        }
        out
    }

    fn stmt(&mut self, st: &Stmt, _depth: usize) -> String {
        match st {
            Stmt::Let(l) => {
                let name = match &l.pat {
                    Pattern::Ident { name, .. } => esc_name(name),
                    _ => "_".into(),
                };
                let ann = self.ty_of_opt(&l.ty);
                match &l.init {
                    Some(e) => {
                        let it0 = self.infer(e);
                        let it = self.concrete(&it0);
                        // SD-18: 注解谎言修复 — init 是动态值(json_decode 链)而注解声明容器/用户类型
                        // → 注解不可满足(__Val 无法产出 AVal 等), 弃注解按动态值寄存(镜像宿主动态现实)
                        let ann = if matches!(&it0, RTy::Named(n) if n == "__Val") && !matches!(ann, RTy::Unknown) { RTy::Unknown } else { ann };
                        // 变量表登记: 注解优先(空数组字面量的推断会具体化成错误类型)
                        if matches!(ann, RTy::Unknown) {
                            self.set_var(&name, it.clone());
                        } else {
                            self.set_var(&name, ann.clone());
                        }
                        let rhs = if matches!(&**e, Expr::Closure { .. }) || self.is_fresh_expr(e) {
                            self.clone_if_container(e, &it)
                        } else {
                            // 值语义: let 初始化 = 拷贝(仅别名可能时; 新造临时免拷)
                            format!("{}.clone()", self.clone_if_container(e, &it))
                        };
                        let tstr = if matches!(ann, RTy::Unknown) {
                            it.rust_str()
                        } else {
                            ann.rust_str()
                        };
                        // 宿主语义: let 绑定的容器也可原位变异(push/set),Rust 侧需 mut
                        let needs_mut = l.is_mut || it.is_container();
                        let kw = if needs_mut { "let mut" } else { "let" };
                        // 仅当容器内层有 Unknown(如 Result<_, String>)时注解,其余交给 rustc 推断
                        // 仅 Opt/Res 构造初始化需要注解(Ok/Err/None 的载荷类型无约束点);
                        // 其余容器推断交给 rustc 从使用点推断(注解反而可能与之冲突)
                        // 异构 Map(dyn): 强制注解 __Map<__Val>(new() 的 V 无约束点)
                        let is_dyn_map = self.dyn_maps.iter().any(|n| *n == name);
                        if is_dyn_map {
                            format!("{} {}: __Map<__Val> = {};", kw, name, rhs)
                        } else if (matches!(it0, RTy::Opt(_)) || matches!(it0, RTy::Res(_, _))) && Emitter::has_inner_unknown(&it0) {
                            format!("{} {}: {} = {};", kw, name, it.rust_str(), rhs)
                        } else if matches!(ann, RTy::Unknown) {
                            format!("{} {} = {};", kw, name, rhs)
                        } else {
                            format!("{} {}: {} = {};", kw, name, tstr, rhs)
                        }
                    }
                    None => {
                        let tstr = if matches!(ann, RTy::Unknown) { "_".into() } else { ann.rust_str() };
                        self.set_var(&name, ann.clone());
                        format!(
                            "{} {}: {} = {};",
                            if l.is_mut { "let mut" } else { "let" },
                            name,
                            tstr,
                            default_value(&ann)
                        )
                    }
                }
            }
            // 表达式语句: match 走语句位(臂值归 (),防臂型不统一)
            Stmt::Expr(e) => {
                // 语句位容器方法 = 原生变异(push 系不再 v.clone() 整容器, O(n) -> O(1))
                if let Expr::Call { callee, args, .. } = &**e {
                    if let Expr::Field { base, field, .. } = &**callee {
                        let bs = self.expr_no_clone(base);
                        let a0 = args.first().map(|a| self.expr(&a.expr));
                        match field.as_str() {
                            "push" if matches!(self.infer(base), RTy::Vec(_)) => {
                                // 值语义: 元素拷贝(循环内 push 后源绑定仍可用)
                                let pv = a0.unwrap_or_default();
                                let pv = if self.is_fresh_expr(&args[0].expr) { pv } else { format!("{}.clone()", pv) };
                                return format!("{}.push({});", bs, pv);
                            }
                            "pop" if matches!(self.infer(base), RTy::Vec(_)) => {
                                return format!("{}.pop();", bs);
                            }
                            "clear" if matches!(self.infer(base), RTy::Vec(_) | RTy::Map(_)) => {
                                return format!("{}.clear();", bs);
                            }
                            "set" if matches!(self.infer(base), RTy::Vec(_)) && args.len() == 2 => {
                                let i_s = self.expr(&args[0].expr);
                                let vs = self.expr(&args[1].expr);
                                let vs = if self.is_fresh_expr(&args[1].expr) { vs } else { format!("{}.clone()", vs) };
                                return format!("{}[({}) as usize] = {};", bs, i_s, vs);
                            }
                            "insert" if matches!(self.infer(base), RTy::Vec(_)) && args.len() == 2 => {
                                let i_s = self.expr(&args[0].expr);
                                let vs = self.expr(&args[1].expr);
                                let vs = if self.is_fresh_expr(&args[1].expr) { vs } else { format!("{}.clone()", vs) };
                                return format!("{}.insert(({}) as usize, {});", bs, i_s, vs);
                            }
                            "remove" if matches!(self.infer(base), RTy::Vec(_)) && args.len() == 1 => {
                                let i_s = self.expr(&args[0].expr);
                                return format!("{}.remove(({}) as usize);", bs, i_s);
                            }
                            _ => {}
                        }
                    }
                }
                if let Expr::Match { scrutinee, arms, .. } = &**e {
                    return format!("{};", self.match_expr(scrutinee, arms, true));
                }
                format!("{};", self.expr(e))
            }
            // 表达式语句一律补分号(println! 宏不带分号也合法,带分号更稳)
            Stmt::Expr(e) => format!("{};", self.expr(e)),
            Stmt::Return(e) => match e {
                Some(e) => {
                    let t = self.infer(e);
                    format!("return {};", self.clone_if_container(e, &t))
                }
                None => "return;".into(),
            },
            // 语句位 if 恒补分号(块尾无分号 if 会被 Rust 当尾表达式, 与非Unit返回型冲突)
            Stmt::If(i) => format!("{};", self.emit_if(i, 0)),
            Stmt::While { cond, body, .. } => {
                self.loop_depth += 1;
                // while true 在新 rustc 中被拒,发射 loop
                let head = if matches!(&**cond, Expr::Bool(true)) { "loop".to_string() } else { format!("while {}", self.expr(cond)) };
                let s = format!("{} {{\n{}}}", head, self.block(body, 1, BlockMode::Stmt));
                self.loop_depth -= 1;
                s
            }
            Stmt::For { pat, iter, body, .. } => {
                let name = match pat {
                    Pattern::Ident { name, .. } => esc_name(name),
                    _ => "_".into(),
                };
                let it_ty = self.infer(iter);
                let saved = self.vars.clone();
                let it_s = self.expr(iter);
                let head = match &it_ty {
                    RTy::Str => format!("for {} in {}.chars().map(|__c| __c.to_string())", name, it_s),
                    RTy::Vec(_) => format!("for {} in {}.iter().cloned()", name, it_s),
                    _ => format!("for {} in ({}).clone()", name, it_s),
                };
                if let RTy::Vec(t) = &it_ty {
                    self.set_var(&name, (**t).clone());
                } else if matches!(it_ty, RTy::Str) {
                    self.set_var(&name, RTy::Str);
                } else {
                    self.set_var(&name, RTy::I64);
                }
                self.loop_depth += 1;
                let body_s = self.block(body, 1, BlockMode::Stmt);
                self.loop_depth -= 1;
                self.vars = saved;
                format!("{} {{\n{}}}", head, body_s)
            }
            // 宿主语义: 循环外的 break 终止当前函数
            Stmt::Break(_) => if self.loop_depth > 0 { "break;".into() } else { "return;".into() },
            Stmt::Continue(_) => if self.loop_depth > 0 { "continue;".into() } else { "return;".into() },
            Stmt::Defer(_) => "/* defer: PoC 未覆盖 */".into(),
            Stmt::TryCatch(t) => self.block(&t.try_block, 0, BlockMode::Stmt),
            Stmt::Block(b) => self.block(b, 0, BlockMode::Stmt),
        }
    }

    fn emit_if(&mut self, i: &IfExpr, depth: usize) -> String {
        let ind = "    ".repeat(depth);
        let mut out = format!("if {} {{\n", self.expr(&i.cond));
        out.push_str(&self.block(&i.then_branch, depth + 1, BlockMode::Stmt));
        out.push_str(&ind);
        if let Some(e) = &i.else_branch {
            match &**e {
                Expr::Block(b) => {
                    out.push_str("} else {\n");
                    out.push_str(&self.block(b, depth + 1, BlockMode::Stmt));
                    out.push_str(&ind);
                    out.push_str("}\n");
                }
                Expr::If(inner) => {
                    out.push_str("} else ");
                    out.push_str(&self.emit_if(inner, depth).trim_start());
                }
                other => {
                    out.push_str("} else {\n");
                    out.push_str(&format!("{}    {};\n", ind, self.expr(other)));
                    out.push_str(&ind);
                    out.push_str("}\n");
                }
            }
        } else {
            out.push_str("}\n");
        }
        out
    }

    fn infer(&mut self, e: &Expr) -> RTy {
        match e {
            Expr::Int(_) => RTy::I64,
            Expr::Float(_) => RTy::F64,
            Expr::Bool(_) => RTy::Bool,
            Expr::Str(_) | Expr::FmtStr(_) => RTy::Str,
            Expr::Ident { name, .. } => {
                if let Some((en, ar)) = self.variant_of(name) {
                    if ar == 0 { return RTy::Named(en); }
                }
                self.var_ty(name)
            }
            Expr::Path(p) => self.var_ty(&p.segments.join("::")),
            Expr::Array(items) => {
                // 异构数组推断: 混装具体类型 -> Vec<__Val>
                let mut uniq: Vec<RTy> = Vec::new();
                for x in items {
                    let t = self.infer(x);
                    if !matches!(t, RTy::Unknown) && !uniq.iter().any(|u| u.rust_str() == t.rust_str()) {
                        uniq.push(t);
                    }
                }
                if uniq.len() >= 2 {
                    return RTy::Vec(Box::new(RTy::Named("__Val".into())));
                }
                RTy::Vec(Box::new(items.first().map(|x| self.infer(x)).unwrap_or(RTy::Unknown)))
            }
            Expr::StructLit { name, .. } => RTy::Named(name.segments.join("::")),
            Expr::Unary { op: UnOp::Neg, expr } => {
                let t = self.infer(expr);
                if matches!(t, RTy::F64) { RTy::F64 } else { RTy::I64 }
            }
            Expr::Unary { expr, .. } => self.infer(expr),
            Expr::Binary { op, lhs, rhs } => {
                let lt = self.infer(lhs);
                let rt = self.infer(rhs);
                match op {
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
                    | BinOp::And | BinOp::Or => RTy::Bool,
                    BinOp::Add if matches!(lt, RTy::Str) || matches!(rt, RTy::Str) => RTy::Str,
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                        if matches!(lt, RTy::F64) || matches!(rt, RTy::F64) { RTy::F64 } else { RTy::I64 }
                    }
                    _ => RTy::I64,
                }
            }
            Expr::Assign { value, .. } => self.infer(value),
            Expr::Call { callee, args, .. } => {
                // SD-16b: run_ui 恒 Unit(FnBody Unit 尾收敛依赖)
                if let Expr::Ident { name, .. } = &**callee {
                    if name == "run_ui" { return RTy::Unit; }
                }
                // Map.new() 构造表达式
                if let Expr::Field { base, field, .. } = &**callee {
                    if field == "new" {
                        if let Expr::Ident { name, .. } = &**base {
                            if name == "Map" {
                                return RTy::Map(Box::new(RTy::Unknown));
                            }
                        }
                    }
                }
                // 方法链推断(宿主迭代器管道): iter 透传, map 取闭包体类型, sum 恒 i64
                if let Expr::Field { base, field, .. } = &**callee {
                    // SD-16b: db 内建模块返回型(? 解包需要)
                    if let Expr::Ident { name, .. } = &**base {
                        if name == "db" {
                            return match field.as_str() {
                                "query" => RTy::Res(Box::new(RTy::Vec(Box::new(RTy::Map(Box::new(RTy::Str))))), Box::new(RTy::Str)),
                                _ => RTy::Res(Box::new(RTy::Unit), Box::new(RTy::Str)),
                            };
                        }
                        // SD-17: http 内建模块返回型
                        if name == "http" {
                            return RTy::Res(Box::new(RTy::Str), Box::new(RTy::Str));
                        }
                    }
                    match field.as_str() {
                        "iter" | "filter" | "cloned" | "collect" => return self.infer(base),
                        // Map 取值族: 按接收者载荷类型回填(get -> Opt(elem), 模式绑定下游类型自洽)
                        "get" => {
                            return match self.infer(base) {
                                RTy::Map(v) => RTy::Opt(Box::new((*v).clone())),
                                RTy::Vec(e) => RTy::Opt(Box::new((*e).clone())),
                                RTy::Named(n) if n == "__Val" => RTy::Named("__Val".into()),
                                _ => RTy::Unknown,
                            };
                        }
                        "unwrap_or" => {
                            return match self.infer(base) {
                                RTy::Opt(x) => *x,
                                RTy::Named(n) if n == "__Val" => RTy::Named("__Val".into()),
                                _ => RTy::Unknown,
                            };
                        }
                        "set" | "insert" => {
                            return match self.infer(base) {
                                RTy::Map(v) => *v,
                                _ => RTy::Unknown,
                            };
                        }
                        "remove" | "pop" => {
                            return match self.infer(base) {
                                RTy::Map(v) => RTy::Opt(Box::new((*v).clone())),
                                RTy::Vec(e) => RTy::Opt(Box::new((*e).clone())),
                                _ => RTy::Unknown,
                            };
                        }
                        "to_i32" | "to_i64" | "len" | "codepoint_at" => return RTy::I64,
                        "to_f64" => return RTy::F64,
                        "trim" | "replace" => return RTy::Str,
                        "split" => return RTy::Vec(Box::new(RTy::Str)),
                        "contains" | "starts_with" | "ends_with" => return RTy::Bool,
                        "keys" => return RTy::Vec(Box::new(RTy::Str)),
                        "values" => return self.infer(base),
                        "map" => {
                            for a in args { self.infer(&a.expr); }
                            let base_t = self.infer(base);
                            let base_elem = match &base_t {
                                RTy::Vec(e) => (**e).clone(),
                                _ => RTy::Unknown,
                            };
                            let elem = match args.first() {
                                Some(a) => match &a.expr {
                                    Expr::Closure { body, .. } => { let t = self.infer(body); if matches!(t, RTy::Unknown) { base_elem } else { t } }
                                    _ => base_elem,
                                },
                                None => base_elem,
                            };
                            return RTy::Vec(Box::new(elem));
                        }
                        "sum" => {
                            for a in args { self.infer(&a.expr); }
                            return match self.infer(base) {
                                RTy::Vec(e) if matches!(*e, RTy::F64) => RTy::F64,
                                _ => RTy::I64,
                            };
                        }
                        _ => {}
                    }
                }
                let name = match &**callee {
                    Expr::Ident { name, .. } => Some(name.clone()),
                    _ => None,
                };
                if let Some(n) = &name {
                    if n == "read_file" || n == "input" { return RTy::Str; }
                    if n == "read_bytes" || n == "base64_decode" || n == "to_bytes" { return RTy::Vec(Box::new(RTy::I64)); }
                    if n == "base64_encode" || n == "json_encode" { return RTy::Str; }
                    if n == "json_decode" { return RTy::Named("__Val".into()); }
                    if n == "write_file" || n == "append_file" || n == "write_bytes" || n == "file_exists" { return RTy::Bool; }
                    if n == "read_line" { return RTy::Str; }
                    if n == "now" || n == "now_ms" { return RTy::I64; }
                    if n == "file_list" { return RTy::Vec(Box::new(RTy::Str)); }
                    if n == "sleep" || n == "print" { return RTy::Unit; }
                }
                if let Some(n) = &name {
                    if let Some((en, _)) = self.variant_of(n) {
                        return RTy::Named(en);
                    }
                    if n == "None" { return RTy::Opt(Box::new(RTy::Unknown)); }
                    if n == "Some" {
                        let t = args.first().map(|a| self.infer(&a.expr)).unwrap_or(RTy::Unknown);
                        return RTy::Opt(Box::new(t));
                    }
                    if n == "Ok" {
                        let t = args.first().map(|a| self.infer(&a.expr)).unwrap_or(RTy::Unknown);
                        return RTy::Res(Box::new(t), Box::new(RTy::Unknown));
                    }
                    if n == "Err" {
                        let t = args.first().map(|a| self.infer(&a.expr)).unwrap_or(RTy::Unknown);
                        return RTy::Res(Box::new(RTy::Unknown), Box::new(t));
                    }
                }
                for a in args {
                    self.infer(&a.expr);
                }
                match name {
                    Some(n) if n == "print" => RTy::Unit,
                    Some(n) => self.fn_ret.get(&n).cloned().unwrap_or(RTy::Unknown),
                    _ => RTy::Unknown,
                }
            }
            Expr::Field { base, field, .. } => {
                let bt = self.infer(base);
                if field == "len" {
                    return RTy::I64;
                }
                match bt {
                    RTy::Named(sn) => {
                        if let Some(fields) = self.structs.get(&sn).cloned() {
                            for (fn2, ft) in fields {
                                if fn2 == *field {
                                    return ft;
                                }
                            }
                        }
                        RTy::Unknown
                    }
                    _ => {
                        // 闭包形参无类型: 程序中唯一持有该字段名的结构体兜底
                        let mut hits: Vec<RTy> = Vec::new();
                        for (_sn, fields) in &self.structs {
                            for (fn2, ft) in fields {
                                if fn2 == field { hits.push(ft.clone()); }
                            }
                        }
                        if hits.len() == 1 { return hits.pop().unwrap(); }
                        RTy::Unknown
                    }
                }
            }
            Expr::Index { base, .. } => {
                let bt = self.infer(base);
                match bt {
                    RTy::Vec(t) => *t,
                    RTy::Map(v) => *v,
                    RTy::Str => RTy::Str,
                    RTy::Named(n) if n == "__Val" => RTy::Named("__Val".into()),
                    _ => RTy::Unknown,
                }
            }
            Expr::Try(x) => {
                let t = self.infer(x);
                match t {
                    RTy::Opt(t) => *t,
                    RTy::Res(a, _) => *a,
                    _ => RTy::Unknown,
                }
            }
            Expr::Range { .. } => RTy::I64,
            Expr::Block(b) => {
                if b.tail.is_none() && matches!(b.stmts.last(), Some(Stmt::Return(_))) {
                    // 全 return 块 = never 位(非 Unit,防尾分号)
                    RTy::Unknown
                } else if b.tail.is_none() {
                    match b.stmts.last() {
                        // 尾随 If 提升为值位: 用 If 值型(分歧让位)
                        Some(Stmt::If(i)) => self.infer(&Expr::If(Box::new((**i).clone()))),
                        _ => RTy::Unit,
                    }
                } else {
                    b.tail.as_ref().map(|t| self.infer(t)).unwrap_or(RTy::Unit)
                }
            }
            Expr::If(i) => {
                // 分歧侧让位: else 为全 return 块(never)时取 then 型,反之亦然
                let tt = i
                    .then_branch
                    .tail
                    .as_ref()
                    .map(|t| self.infer(t))
                    .unwrap_or(RTy::Unit);
                match &i.else_branch {
                    Some(e) => {
                        let et = self.infer(e);
                        match (&tt, &et) {
                            (_, RTy::Unknown) => tt,
                            (RTy::Unknown, _) => et,
                            _ => et,
                        }
                    }
                    None => tt,
                }
            }
            Expr::Match { arms, .. } => arms
                .first()
                .map(|a| self.infer(&a.value))
                .unwrap_or(RTy::Unknown),
            _ => RTy::Unknown,
        }
    }

    fn expr(&mut self, e: &Expr) -> String {
        match e {
            Expr::Int(n) => format!("{}i64", n),
            Expr::Float(f) => format!("{}f64", f),
            Expr::Bool(b) => format!("{}", b),
            Expr::Str(s) => format!("{}.to_string()", rust_str_lit(s)),
            Expr::FmtStr(s) => self.fstr(s),
            Expr::Ident { name, .. } => {
                let n = self.ident_emit(name);
                let t = self.var_ty(name);
                match t {
                    // 递归指针绑定: 宿主读 = T 值拷贝
                    RTy::BoxedT(_) => format!("(*{}).clone()", n),
                    t2 if t2.is_container() && !matches!(t2, RTy::Str) => format!("{}.clone()", n),
                    _ => n,
                }
            }
            Expr::Path(p) => esc_name(&p.segments.join("::")),
            Expr::Array(items) => {
                if items.is_empty() {
                    return "Vec::new()".into();
                }
                // 异构数组(混装具体类型) -> Vec<__Val> 元素逐个 into(W54-b)
                let tys: Vec<RTy> = items.iter().map(|x| self.infer(x)).collect();
                let mut uniq: Vec<String> = Vec::new();
                for t in &tys {
                    if !matches!(t, RTy::Unknown) {
                        let d2 = t.rust_str();
                        if !uniq.contains(&d2) { uniq.push(d2); }
                    }
                }
                if uniq.len() >= 2 {
                    // 显式构造(元素 .into() 的目标在 vec![..] 内不可推断)
                    let parts: Vec<String> = items.iter().map(|x| {
                        let es = self.expr(x);
                        match self.infer(x) {
                            RTy::I64 => format!("__Val::I({})", es),
                            RTy::F64 => format!("__Val::F({})", es),
                            RTy::Bool => format!("__Val::B({})", es),
                            RTy::Str => format!("__Val::S({})", es),
                            RTy::Named(n) if n == "__Val" => es,
                            _ => format!("{}.into()", es),
                        }
                    }).collect();
                    return format!("vec![{}]", parts.join(", "));
                }
                let parts: Vec<String> = items.iter().map(|x| self.expr(x)).collect();
                format!("vec![{}]", parts.join(", "))
            }
            Expr::StructLit { name, fields } => {
                let mut s = format!("{} {{", name.segments.join("::"));
                let mut provided: Vec<String> = Vec::new();
                for (fn2, fe) in fields {
                    // 值语义: 字段初始化 = 拷贝(防源绑定被 move)
                    s.push_str(&format!(" {}: {}.clone(),", fn2, self.expr(fe)));
                    provided.push(fn2.clone());
                }
                // 宿主语义: 省略字段 = 缺省值(Nil 对应空默认)
                let sn = name.segments.join("::");
                if let Some(declared) = self.structs.get(&sn).cloned() {
                    for (dfn, dft) in declared {
                        if !provided.contains(&dfn) {
                            s.push_str(&format!(" {}: {},", dfn, default_value(&dft)));
                        }
                    }
                }
                s.push_str(" }");
                s
            }
            Expr::Unary { op: UnOp::Neg, expr } => {
                if matches!(self.infer(expr), RTy::F64) { format!("(-{})", self.expr(expr)) }
                else { format!("__neg({})", self.expr(expr)) }
            }
            Expr::Unary { op: UnOp::Not, expr } => format!("!({})", self.expr(expr)),
            Expr::Unary { op: UnOp::Ref, expr } => format!("&({})", self.expr(expr)),
            Expr::Unary { op: UnOp::Deref, expr } => format!("*({})", self.expr(expr)),
            Expr::Binary { op, lhs, rhs } => self.binop(op, lhs, rhs),
            Expr::Assign { op, target, value } => self.assign_emit(op, target, value),
            Expr::Call { callee, args, .. } => self.call(callee, args),
            Expr::Field { base, field, .. } => {
                let bt = self.infer(base);
                if field == "len" {
                    return self.method_call(base, "len", &[]);
                }
                if let RTy::Named(sn) = &bt {
                    if self.structs.contains_key(sn) {
                        return format!("{}.{}.clone()", self.expr(base), field);
                    }
                }
                format!("{}.{}", self.expr(base), field)
            }
            Expr::Index { base, index } => {
                let bt = self.infer(base);
                let s = self.index_emit(base, index);
                match bt {
                    // 容器元素读 = 拷贝(值语义); Map/Str 助手已返回所有值
                    RTy::Map(_) | RTy::Str => s,
                    _ => format!("{}.clone()", s),
                }
            }
            Expr::Try(x) => {
                // 宿主: 失败向上传播,未捕获则 CLI 报错退出; 发射为解包助手(失败 stderr+exit)
                // 非容器值(? 透传语义, 如 to_f64() 的数字结果)原样通过
                let t = self.infer(x);
                let s = self.expr(x);
                match t {
                    RTy::Opt(_) => format!("__try_opt({})", s),
                    RTy::Res(_, _) => format!("__try_res({})", s),
                    _ => s,
                }
            }
            Expr::Range { start, end } => {
                let a = start.as_ref().map(|x| self.expr(x)).unwrap_or_default();
                let b = end.as_ref().map(|x| self.expr(x)).unwrap_or_default();
                format!("{}..{}", a, b)
            }
            Expr::Block(b) => {
                let inner = self.block(b, 0, BlockMode::Expr);
                format!("{{ {} }}", inner.trim_end())
            }
            Expr::If(i) => self.if_expr(i),
            Expr::Match { scrutinee, arms, .. } => self.match_expr(scrutinee, arms, false),
            Expr::Closure { params, body, .. } => {
                let ps: Vec<String> = params
                    .iter()
                    .map(|p| {
                        if let Some(t) = &p.ty {
                            format!("{}: {}", esc_name(&p.name), self.ty_of(t).rust_str())
                        } else {
                            esc_name(&p.name)
                        }
                    })
                    .collect();
                format!("move |{}| {}", ps.join(", "), self.expr(body))
            }
            // SD-16b: 回调体/渲染体上下文中, go{}/ui{状态赋值} 展开为普通块
            Expr::Go { block, .. } | Expr::UiOp { block, .. } if !self.ui_st_fields.is_empty() => {
                let mut b = String::from("{\n");
                for st in &block.stmts {
                    b.push_str(&self.stmt(st, 0));
                }
                if let Some(t) = &block.tail {
                    b.push_str(&format!("{};\n", self.expr(t)));
                }
                b.push_str("}");
                b
            }
            // SD-17: go{} 真线程(非 UI 上下文) — 快照捕获元组 + move 闭包解构,
            // 外部变量不受线程影响(与解释器顺序执行的顺序分歧已登记)
            Expr::Go { block, .. } if self.ui_st_fields.is_empty() => {
                let mut bound = Vec::new();
                let mut free = Vec::new();
                self.free_idents_block(block, &mut bound, &mut free);
                let mut caps: Vec<(String, RTy)> = Vec::new();
                for f in free {
                    if self.fns.contains_key(&f) { continue; }
                    if self.globals.contains_key(&f) { continue; }
                    if crate::hir::BUILTIN_GLOBALS.contains(&f.as_str()) { continue; }
                    if f == "db" || f == "http" || f == "json" { continue; }
                    let t = self.infer(&Expr::Ident { name: f.clone(), span: crate::token::Span::new(0, 0) });
                    if matches!(t, RTy::Unknown) { continue; }
                    caps.push((f, t));
                }
                let mut s = String::new();
                if caps.is_empty() {
                    s.push_str("__go_spawn(Box::new(move || {\n");
                } else {
                    let names: Vec<String> = caps.iter().map(|(f, _)| esc_name(f).clone()).collect();
                    let clones: Vec<String> = caps.iter().map(|(f, _)| format!("{}.clone()", esc_name(f))).collect();
                    s.push_str(&format!("let __go_c = ({});\n", clones.join(", ")));
                    s.push_str(&format!("__go_spawn(Box::new(move || {{\n    let ({}) = __go_c;\n", names.join(", ")));
                }
                s.push_str(&self.block(block, 1, BlockMode::Stmt));
                s.push_str("}));");
                s
            }
            Expr::Go { .. } => "/* go: 占位 */".into(),
            Expr::UiOp { block, .. } => self.ui_block_expr(block),
            Expr::Paren(x) => format!("({})", self.expr(x)),
            Expr::Tuple(items) => {
                let parts: Vec<String> = items.iter().map(|x| self.expr(x)).collect();
                format!("({})", parts.join(", "))
            }
        }
    }

    // ===== SD-16: ui{} 块发射 =====
    // 控件构造为真实语句; Window 的尾随块 = 子控件作用域(parent 句柄线穿);
    // Input/List 第二参字符串字面量 = 具名 @global 句柄注入; Button 第二参 = 回调名;
    // 块尾登记 __ui_on + __ui_run()(HEADLESS 环境变量下运行时自动跳过消息循环)。
    fn ui_block_expr(&mut self, b: &crate::ast::Block) -> String {
        self.ui_n = 0;
        let mut out = String::from("{\n");
        self.ui_stmts(&b.stmts, "0", &mut out);
        if let Some(t) = &b.tail {
            // 单语句块: 尾表达式即控件构造(parse_block 把末位 Expr 提升为 tail)
            self.ui_expr(t, "0", &mut out);
        }
        let mut seen: Vec<String> = Vec::new();
        let cbs = self.ui_cbs.clone();
        for n in &cbs {
            if seen.contains(n) { continue; }
            if !self.fns.contains_key(n) { continue; }
            seen.push(n.clone());
            out.push_str(&format!("    __ui_on({}, __cb_{});\n", rust_str_lit(n), esc_name(n)));
        }
        out.push_str("    __ui_run();\n}");
        out
    }

    fn ui_stmts(&mut self, stmts: &[Stmt], parent: &str, out: &mut String) {
        for st in stmts {
            match st {
                Stmt::Expr(e) => self.ui_expr(e, parent, out),
                other => {
                    let s = self.stmt(other, 0);
                    out.push_str("    ");
                    out.push_str(&s);
                    out.push('\n');
                }
            }
        }
    }

    /// ui 块内实参发射: Str 实参加 &(产物约定 expr(Str) 出 String, __ui_* 收 &str)
    fn ui_arg(&mut self, a: &crate::ast::CallArg) -> String {
        let is_s = matches!(self.infer(&a.expr), RTy::Str);
        let x = self.expr(&a.expr);
        if is_s { format!("&{}", x) } else { x }
    }

    fn ui_expr(&mut self, e: &Expr, parent: &str, out: &mut String) {
        // SD-16b: 回调体内的嵌套 ui{ 状态赋值 }/go{ } = 普通块(状态引用经 ui_st_fields 改写)
        if let (Expr::UiOp { block, .. } | Expr::Go { block, .. }, true) = (e, !self.ui_st_fields.is_empty()) {
            out.push_str("    {\n");
            for st in &block.stmts {
                let s = self.stmt(st, 0);
                out.push_str("    ");
                out.push_str(&s);
                out.push('\n');
            }
            if let Some(t) = &block.tail {
                let ts = self.expr(t);
                out.push_str(&format!("    {};\n", ts));
            }
            out.push_str("    }\n");
            return;
        }
        // ui 块内嵌套 ui{}/go{} — R1 语句级形态不支持, 原样占位
        if matches!(e, Expr::UiOp { .. } | Expr::Go { .. }) {
            out.push_str("    /* ui/go: 占位 */\n");
            return;
        }
        // Text(...).font_size(n) — 控件方法链
        if let Expr::Call { callee, args, .. } = e {
            if let Expr::Field { base, field, .. } = &**callee {
                if field == "font_size" {
                    if let Expr::Call { callee: bc, args: bargs, .. } = &**base {
                        if let Expr::Ident { name, .. } = &**bc {
                            if name == "Text" {
                                let t0 = bargs.first().map(|a| self.ui_arg(a)).unwrap_or_else(|| "\"\"".into());
                                let px = args.first().map(|a| self.expr(&a.expr)).unwrap_or_else(|| "28".into());
                                let v = format!("__ui_w{}", self.ui_n);
                                self.ui_n += 1;
                                out.push_str(&format!("    let {} = __ui_text_new({}, {});\n", v, parent, t0));
                                out.push_str(&format!("    __ui_set_font_h({}, {});\n", v, px));
                                return;
                            }
                        }
                    }
                }
            }
            if let Expr::Ident { name, .. } = &**callee {
                match name.as_str() {
                    "Window" => {
                        let title = args.first().map(|a| self.ui_arg(a)).unwrap_or_else(|| "\"\"".into());
                        let w = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_else(|| "320".into());
                        let h = args.get(2).map(|a| self.expr(&a.expr)).unwrap_or_else(|| "240".into());
                        let v = format!("__ui_w{}", self.ui_n);
                        self.ui_n += 1;
                        out.push_str(&format!("    let {} = __ui_window_new({}, {}, {});\n", v, title, w, h));
                        for a in args {
                            if let Expr::Closure { body, .. } = &a.expr {
                                if let Expr::Block(cb) = &**body {
                                    self.ui_stmts(&cb.stmts, &v, out);
                                    if let Some(t) = &cb.tail {
                                        self.ui_expr(t, &v, out);
                                    }
                                }
                            }
                        }
                        return;
                    }
                    "Text" => {
                        let t0 = args.first().map(|a| self.ui_arg(a)).unwrap_or_else(|| "\"\"".into());
                        out.push_str(&format!("    let _ = __ui_text_new({}, {});\n", parent, t0));
                        return;
                    }
                    "Input" => {
                        let ph = args.first().map(|a| self.ui_arg(a)).unwrap_or_else(|| "\"\"".into());
                        let bind = args.get(1).and_then(|a| match &a.expr {
                            Expr::Str(s) => Some(s.clone()),
                            _ => None,
                        });
                        let call = format!("__ui_input_new({}, {})", parent, ph);
                        match bind {
                            Some(g) if self.globals.contains_key(&g) => {
                                out.push_str(&format!("    *__g_{}() = {};\n", esc_name(&g), call));
                            }
                            _ => out.push_str(&format!("    let _ = {};\n", call)),
                        }
                        return;
                    }
                    // SD-16b: TextInput(bind = <状态字段>, type = number) — 命名实参形态
                    "TextInput" => {
                        let mut ph = "\"\"".to_string();
                        let mut bind_field: Option<String> = None;
                        let mut numeric = false;
                        for a in args {
                            match a.name.as_deref() {
                                Some("bind") => {
                                    if let Expr::Ident { name: f, .. } = &a.expr { bind_field = Some(f.clone()); }
                                }
                                Some("type") => {
                                    if matches!(&a.expr, Expr::Ident { name, .. } if name == "number") { numeric = true; }
                                }
                                _ => { if a.name.is_none() || a.name.as_deref() == Some("placeholder") { ph = self.ui_arg(a); } }
                            }
                        }
                        let v = format!("__ui_w{}", self.ui_n);
                        self.ui_n += 1;
                        out.push_str(&format!("    let {} = __ui_input_new_ex({}, {}, {});\n", v, parent, ph, numeric));
                        if let (Some(f), Some(comp)) = (&bind_field, &self.ui_comp) {
                            out.push_str(&format!("    __ui_bind({}, {}, {});\n", v, rust_str_lit(comp), rust_str_lit(f)));
                            if self.ui_st_fields.contains(f) {
                                out.push_str(&format!("    __ui_set_text({}, &{}.clone());\n", v, esc_name(f)));
                            }
                        }
                        return;
                    }
                    "Button" => {
                        let label = args.first().map(|a| self.ui_arg(a)).unwrap_or_else(|| "\"\"".into());
                        // 尾随闭包 = 匿名回调(M7-R2); 字符串第二参 = 具名回调(M7-R1)
                        let anon = args.iter().find(|a| matches!(&a.expr, Expr::Closure { .. }));
                        let cb = args.get(1).and_then(|a| match &a.expr {
                            Expr::Str(s) => Some(s.clone()),
                            _ => None,
                        });
                        if let Some(Expr::Closure { body, .. }) = anon.map(|a| &a.expr) {
                            if let Expr::Block(cbb) = &**body {
                                let comp = match &self.ui_comp { Some(c) => c.clone(), None => {
                                    out.push_str(&format!("    /* 匿名 Button: 语句级形态未注册 */\n    let _ = __ui_button_new({}, {}, \"\");\n", parent, label));
                                    return;
                                }};
                                let site = format!("{}", self.ui_site_n);
                                self.ui_site_n += 1;
                                let v = format!("__ui_w{}", self.ui_n);
                                self.ui_n += 1;
                                out.push_str(&format!("    let {} = __ui_button_new({}, {}, \"\");\n", v, parent, label));
                                // 捕获扫描: 自由变量过滤(状态字段/fn/全局/内建/模块名)
                                let mut bound = Vec::new();
                                let mut free = Vec::new();
                                self.free_idents_block(cbb, &mut bound, &mut free);
                                let mut cap_fields: Vec<(String, RTy)> = Vec::new();
                                for f in free {
                                    if self.ui_st_fields.contains(&f) { continue; }
                                    if self.fns.contains_key(&f) { continue; }
                                    if self.globals.contains_key(&f) { continue; }
                                    if crate::hir::BUILTIN_GLOBALS.contains(&f.as_str()) { continue; }
                                    if f == "db" || f == "http" || f == "json" { continue; }
                                    let t = self.infer(&Expr::Ident { name: f.clone(), span: crate::token::Span::new(0, 0) });
                                    if matches!(t, RTy::Unknown) { continue; }
                                    cap_fields.push((f, t));
                                }
                                if cap_fields.is_empty() {
                                    out.push_str(&format!("    __ui_set_cb({}, {}_s{} as usize, None);\n", v, esc_name(&comp), site));
                                } else {
                                    let cap_name = format!("__Cap_{}_{}", comp, site);
                                    let mut inits = Vec::new();
                                    for (f, _) in &cap_fields {
                                        inits.push(format!("{}: {}.clone()", esc_name(f), esc_name(f)));
                                    }
                                    out.push_str(&format!(
                                        "    __ui_set_cb({}, {}_s{} as usize, Some(Box::new({} {{ {} }})));\n",
                                        v, esc_name(&comp), site, cap_name, inits.join(", ")));
                                }
                                self.ui_pending_cbs.push(UiPendingCb {
                                    name: format!("{}_s{}", esc_name(&comp), site),
                                    cap_name: if cap_fields.is_empty() { None } else { Some(format!("__Cap_{}_{}", comp, site)) },
                                    cap_fields,
                                    body: (**cbb).clone(),
                                    comp,
                                });
                                return;
                            }
                        }
                        match cb {
                            Some(c) if self.fns.contains_key(&c) => {
                                if !self.ui_cbs.contains(&c) { self.ui_cbs.push(c.clone()); }
                                out.push_str(&format!("    let _ = __ui_button_new({}, {}, {});\n",
                                    parent, label, rust_str_lit(&c)));
                            }
                            _ => out.push_str(&format!("    let _ = __ui_button_new({}, {}, \"\");\n", parent, label)),
                        }
                        return;
                    }
                    "List" => {
                        // 双形态: 首参字符串字面量 = 列表框句柄注入(M7-R1); 其余 + 尾闭包 = 逐行声明式(M7-R2)
                        let bind = args.first().and_then(|a| match &a.expr {
                            Expr::Str(s) => Some(s.clone()),
                            _ => None,
                        });
                        if bind.is_none() {
                            if let Some(cl) = args.iter().find(|a| matches!(&a.expr, Expr::Closure { .. })) {
                                if let Expr::Closure { params, body, .. } = &cl.expr {
                                    let rname = params.first().map(|p| p.name.clone()).unwrap_or_else(|| "__r".into());
                                    let vec_expr = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                                    let vt = self.infer(&args[0].expr);
                                    let elem = match &vt { RTy::Vec(el) => (**el).clone(), _ => RTy::Unknown };
                                    self.set_var(&rname, elem);
                                    out.push_str(&format!("    for {} in ({}).clone() {{\n", esc_name(&rname), vec_expr));
                                    if let Expr::Block(lb) = &**body {
                                        self.ui_stmts(&lb.stmts, parent, out);
                                        if let Some(t) = &lb.tail { self.ui_expr(t, parent, out); }
                                    }
                                    out.push_str("    }\n");
                                    return;
                                }
                            }
                        }
                        let call = format!("__ui_listbox_new({})", parent);
                        match bind {
                            Some(g) if self.globals.contains_key(&g) => {
                                out.push_str(&format!("    *__g_{}() = {};\n", esc_name(&g), call));
                            }
                            _ => out.push_str(&format!("    let _ = {};\n", call)),
                        }
                        return;
                    }
                    "ListItem" | "Column" => {
                        // 透明容器: 子控件直入当前纵向流
                        for a in args {
                            if let Expr::Closure { body, .. } = &a.expr {
                                if let Expr::Block(cb) = &**body {
                                    self.ui_stmts(&cb.stmts, parent, out);
                                    if let Some(t) = &cb.tail { self.ui_expr(t, parent, out); }
                                }
                            }
                        }
                        return;
                    }
                    "Row" => {
                        out.push_str(&format!("    __ui_row_begin({});\n", parent));
                        for a in args {
                            if let Expr::Closure { body, .. } = &a.expr {
                                if let Expr::Block(cb) = &**body {
                                    self.ui_stmts(&cb.stmts, parent, out);
                                    if let Some(t) = &cb.tail { self.ui_expr(t, parent, out); }
                                }
                            }
                        }
                        out.push_str("    __ui_row_end();\n");
                        return;
                    }
                    _ => {}
                }
            }
        }
        // 非控件表达式语句
        let s = self.expr(e);
        out.push_str("    ");
        out.push_str(&s);
        out.push_str(";\n");
    }

    fn emit_component(&mut self, u: &crate::ast::UiDef) -> String {
        let n = u.name.clone();
        let fields = self.comp_fields(u);
        let fnames: Vec<String> = fields.iter().map(|(f, _, _)| f.clone()).collect();
        let mut s = String::new();
        // __St 结构 + Default
        s += &format!("#[derive(Clone)]\nstruct __St_{} {{\n", n);
        for (f, t, _) in &fields { s += &format!("    {}: {},\n", esc_name(f), t.rust_str()); }
        s += "}\n\n";
        s += &format!("impl Default for __St_{} {{\n    fn default() -> Self {{\n        __St_{} {{\n", n, n);
        for (f, t, _) in &fields { s += &format!("            {}: {},\n", esc_name(f), default_value(t)); }
        s += "        }\n    }\n}\n\n";
        // 状态访问器(OnceLock<Mutex> + default 初始化)
        s += &format!("fn __st_{}() -> std::sync::MutexGuard<'static, __St_{}> {{\n", n, n);
        s += "    static __S: std::sync::OnceLock<std::sync::Mutex<__St_";
        s += &n;
        s += ">> = std::sync::OnceLock::new();\n";
        s += &format!("    __S.get_or_init(|| std::sync::Mutex::new(__St_{}::default())).lock().unwrap()\n}}\n\n", n);
        // bind 同步器(回调派发前由回调体序言调用)
        let binds = u.render.as_ref().map(|rb| { let mut b = Vec::new(); self.collect_binds_block(rb, &mut b); b }).unwrap_or_default();
        s += &format!("fn __ui_sync_{}() {{\n", n);
        s += &format!("    let vals = __ui_bindvals_drain(\"{}\");\n", n);
        s += "    if vals.is_empty() { return; }\n";
        s += &format!("    let mut st = __st_{}();\n", n);
        s += "    for (f, v) in vals {\n        match f.as_str() {\n";
        for b in &binds { s += &format!("            \"{}\" => st.{} = v,\n", b, esc_name(b)); }
        s += "            _ => {}\n        }\n    }\n}\n\n";
        // 渲染 thunk: 状态字段以 &mut 槽暴露(读自动解引用, 赋值经 ui_st_fields 改写 *f)
        s += &format!("extern \"C\" fn __ui_render_{}() {{\n", n);
        s += &format!("    let st = &mut *__st_{}();\n", n);
        for (f, _, _) in &fields { s += &format!("    let {} = &mut st.{};\n", esc_name(f), esc_name(f)); }
        self.ui_comp = Some(n.clone());
        self.ui_st_fields = fnames.clone();
        self.ui_site_n = 0;
        self.ui_n = 0;
        let saved_vars = self.vars.clone();
        self.vars.clear();
        for (f, t, _) in &fields { self.set_var(f, t.clone()); }
        if let Some(rb) = &u.render {
            let mut body = String::new();
            self.ui_stmts(&rb.stmts, "__ui_root()", &mut body);
            if let Some(t) = &rb.tail { self.ui_expr(t, "__ui_root()", &mut body); }
            s += &body;
        }
        self.vars = saved_vars;
        self.ui_st_fields.clear();
        self.ui_comp = None;
        s += "}\n\n";
        // 组件入口: 状态初始化(声明初始式) → 建窗(props) → 注册渲染 → 首渲染 → 消息循环
        s += &format!("fn __ui_comp_{}() {{\n", n);
        let mut init_parts = Vec::new();
        for (f, t, init) in &fields {
            let v = match init {
                Some(e) => {
                    if self.is_fresh_expr(e) { self.expr(e) } else { format!("{}.clone()", self.expr(e)) }
                }
                None => default_value(t),
            };
            init_parts.push(format!("{}: {}", esc_name(f), v));
        }
        s += &format!("    *__st_{}() = __St_{} {{ {} }};\n", n, n, init_parts.join(", "));
        let mut title = "\"Aine\"".to_string();
        let mut size = "(640, 480)".to_string();
        for p in &u.props {
            match p.name.as_str() {
                "title" => { let t0 = self.infer(&p.value); title = self.clone_if_container(&p.value, &t0); }
                "size" => size = self.expr(&p.value),
                _ => {}
            }
        }
        s += &format!("    let __t = {};\n    let __sz = {};\n", title, size);
        s += "    let __root = __ui_window_new(&__t, (__sz).0 as i64, (__sz).1 as i64);\n";
        s += "    __ui_set_root(__root);\n";
        s += &format!("    __ui_set_render(__ui_render_{});\n", n);
        s += &format!("    __ui_render_{}();\n", n);
        s += "    __ui_run();\n}\n\n";
        s
    }

    fn emit_pending_cb(&mut self, cb: &UiPendingCb) -> String {
        let comp_def = self.components.iter().find(|c| c.name == cb.comp).cloned();
        let mut s = String::new();
        if let Some(cn) = &cb.cap_name {
            s += &format!("#[derive(Clone)]\nstruct {} {{\n", cn);
            for (f, t) in &cb.cap_fields { s += &format!("    {}: {},\n", esc_name(f), t.rust_str()); }
            s += "}\n\n";
        }
        s += &format!("extern \"C\" fn {}(cap: usize) {{\n", cb.name);
        if let Some(cn) = &cb.cap_name {
            s += &format!("    let __cap = unsafe {{ Box::from_raw(cap as *mut {}) }};\n", cn);
            for (f, _) in &cb.cap_fields { s += &format!("    let {} = __cap.{};\n", esc_name(f), esc_name(f)); }
        } else {
            s += "    let _ = cap;\n";
        }
        s += &format!("    __ui_sync_{}();\n", cb.comp);
        s += &format!("    let st = &mut *__st_{}();\n", cb.comp);
        let mut stf = Vec::new();
        let saved_vars = self.vars.clone();
        self.vars.clear();
        if let Some(u) = &comp_def {
            for sl in &u.states {
                if let Some(f) = sl.pat.ident_name() {
                    let t = self.ty_of_opt(&sl.ty);
                    let t = if matches!(t, RTy::Unknown) { RTy::I64 } else { t };
                    self.set_var(&f, t.clone());
                    stf.push(f);
                }
            }
        }
        for (f, t) in &cb.cap_fields { self.set_var(f, t.clone()); }
        self.ui_st_fields = stf.clone();
        for f in &stf { s += &format!("    let {} = &mut st.{};\n", esc_name(f), esc_name(f)); }
        s += "    {\n";
        let inner = self.block(&cb.body, 1, BlockMode::Stmt);
        s += &inner;
        s += "    }\n";
        s += "    __ui_rerender();\n";
        self.vars = saved_vars;
        self.ui_st_fields.clear();
        self.ui_comp = None;
        s += "}\n\n";
        s
    }

    /// 组件状态字段 (name, RTy, init)
    fn comp_fields(&self, u: &crate::ast::UiDef) -> Vec<(String, RTy, Option<crate::ast::Expr>)> {
        let mut out = Vec::new();
        for sl in &u.states {
            let fname = match sl.pat.ident_name() { Some(f) => f, None => continue };
            let ft = self.ty_of_opt(&sl.ty);
            let ft = if matches!(ft, RTy::Unknown) { RTy::I64 } else { ft };
            out.push((fname, ft, sl.init.as_ref().map(|b| (**b).clone())));
        }
        out
    }

    /// 渲染块 TextInput bind 字段收集
    fn collect_binds_block(&self, b: &crate::ast::Block, out: &mut Vec<String>) {
        for st in &b.stmts { self.collect_binds_stmt(st, out); }
        if let Some(t) = &b.tail { self.collect_binds_expr(t, out); }
    }
    fn collect_binds_stmt(&self, st: &Stmt, out: &mut Vec<String>) {
        match st {
            Stmt::Let(l) => { if let Some(e) = &l.init { self.collect_binds_expr(e, out); } }
            Stmt::Expr(e) | Stmt::Defer(e) => self.collect_binds_expr(e, out),
            Stmt::If(i) => {
                self.collect_binds_expr(&i.cond, out);
                self.collect_binds_block(&i.then_branch, out);
                if let Some(el) = &i.else_branch {
                    if let Expr::Block(eb) = &**el { self.collect_binds_block(eb, out); } else { self.collect_binds_expr(el, out); }
                }
            }
            Stmt::While { cond, body, .. } => { self.collect_binds_expr(cond, out); self.collect_binds_block(body, out); }
            Stmt::For { iter, body, .. } => { self.collect_binds_expr(iter, out); self.collect_binds_block(body, out); }
            Stmt::Block(b) => self.collect_binds_block(b, out),
            Stmt::TryCatch(t) => { self.collect_binds_block(&t.try_block, out); self.collect_binds_block(&t.catch_block, out); }
            _ => {}
        }
    }
    fn collect_binds_expr(&self, e: &Expr, out: &mut Vec<String>) {
        match e {
            Expr::Call { callee, args, .. } => {
                if let Expr::Ident { name, .. } = &**callee {
                    if name == "TextInput" {
                        for a in args {
                            if a.name.as_deref() == Some("bind") {
                                if let Expr::Ident { name: f, .. } = &a.expr { out.push(f.clone()); }
                            }
                        }
                    }
                }
                if let Expr::Field { base, .. } = &**callee { self.collect_binds_expr(base, out); }
                for a in args { self.collect_binds_expr(&a.expr, out); }
            }
            Expr::Field { base, .. } | Expr::Index { base, index: _ } | Expr::Unary { expr: base, .. } | Expr::Try(base) | Expr::Paren(base) => self.collect_binds_expr(base, out),
            Expr::Binary { lhs, rhs, .. } => { self.collect_binds_expr(lhs, out); self.collect_binds_expr(rhs, out); }
            Expr::Assign { target, value, .. } => { self.collect_binds_expr(target, out); self.collect_binds_expr(value, out); }
            Expr::Closure { body, .. } => self.collect_binds_expr(body, out),
            Expr::Block(b) => self.collect_binds_block(b, out),
            Expr::If(i) => {
                self.collect_binds_expr(&i.cond, out);
                self.collect_binds_block(&i.then_branch, out);
                if let Some(el) = &i.else_branch {
                    if let Expr::Block(eb) = &**el { self.collect_binds_block(eb, out); } else { self.collect_binds_expr(el, out); }
                }
            }
            Expr::Match { scrutinee, arms, .. } => {
                self.collect_binds_expr(scrutinee, out);
                for arm in arms { self.collect_binds_expr(&arm.value, out); }
            }
            Expr::Tuple(items) => { for x in items { self.collect_binds_expr(x, out); } }
            _ => {}
        }
    }

    /// 回调体自由变量扫描: 引用但未在本体绑定的 Ident(排除状态字段在调用方过滤)
    fn free_idents_block(&self, b: &crate::ast::Block, bound: &mut Vec<String>, free: &mut Vec<String>) {
        for st in &b.stmts { self.free_idents_stmt(st, bound, free); }
        if let Some(t) = &b.tail { self.free_idents_expr(t, bound, free); }
    }
    fn free_idents_stmt(&self, st: &Stmt, bound: &mut Vec<String>, free: &mut Vec<String>) {
        match st {
            Stmt::Let(l) => {
                if let Some(e) = &l.init { self.free_idents_expr(e, bound, free); }
                if let Some(f) = l.pat.ident_name() { bound.push(f); }
            }
            Stmt::Expr(e) | Stmt::Defer(e) => self.free_idents_expr(e, bound, free),
            Stmt::If(i) => {
                self.free_idents_expr(&i.cond, bound, free);
                self.free_idents_block(&i.then_branch, bound, free);
                if let Some(el) = &i.else_branch {
                    if let Expr::Block(eb) = &**el { self.free_idents_block(eb, bound, free); } else { self.free_idents_expr(el, bound, free); }
                }
            }
            Stmt::While { cond, body, .. } => { self.free_idents_expr(cond, bound, free); self.free_idents_block(body, bound, free); }
            Stmt::For { pat, iter, body, .. } => {
                self.free_idents_expr(iter, bound, free);
                if let Some(v) = pat.ident_name() { bound.push(v); }
                self.free_idents_block(body, bound, free);
            }
            Stmt::Block(b) => self.free_idents_block(b, bound, free),
            Stmt::TryCatch(t) => {
                self.free_idents_block(&t.try_block, bound, free);
                if let Some(p) = &t.catch_param { bound.push(p.name.clone()); }
                self.free_idents_block(&t.catch_block, bound, free);
            }
            Stmt::Return(Some(e)) => self.free_idents_expr(e, bound, free),
            _ => {}
        }
    }
    fn pat_bind_names(&self, pat: &crate::ast::Pattern, bound: &mut Vec<String>) {
        if let Some(n) = pat.ident_name() { bound.push(n); }
    }
    fn free_idents_expr(&self, e: &Expr, bound: &mut Vec<String>, free: &mut Vec<String>) {
        match e {
            Expr::Ident { name, .. } => {
                if !bound.contains(name) && !free.contains(name) { free.push(name.clone()); }
            }
            Expr::Call { callee, args, .. } => {
                // 调用目标名不是捕获(fn 调用/变体构造); db.init 的 base db 同理不排除(base 仍走 Field 臂)
                if let Expr::Field { base, .. } = &**callee { self.free_idents_expr(base, bound, free); }
                for a in args { self.free_idents_expr(&a.expr, bound, free); }
            }
            Expr::Field { base, .. } => self.free_idents_expr(base, bound, free),
            Expr::Index { base, index } => { self.free_idents_expr(base, bound, free); self.free_idents_expr(index, bound, free); }
            Expr::Unary { expr, .. } | Expr::Try(expr) | Expr::Paren(expr) => self.free_idents_expr(expr, bound, free),
            Expr::Binary { lhs, rhs, .. } => { self.free_idents_expr(lhs, bound, free); self.free_idents_expr(rhs, bound, free); }
            Expr::Assign { target, value, .. } => { self.free_idents_expr(target, bound, free); self.free_idents_expr(value, bound, free); }
            Expr::Closure { params, body, .. } => {
                let nb = bound.len();
                for p in params { bound.push(p.name.clone()); }
                self.free_idents_expr(body, bound, free);
                bound.truncate(nb);
            }
            Expr::Block(b) => self.free_idents_block(b, bound, free),
            Expr::If(i) => {
                self.free_idents_expr(&i.cond, bound, free);
                self.free_idents_block(&i.then_branch, bound, free);
                if let Some(el) = &i.else_branch {
                    if let Expr::Block(eb) = &**el { self.free_idents_block(eb, bound, free); } else { self.free_idents_expr(el, bound, free); }
                }
            }
            Expr::Match { scrutinee, arms, .. } => {
                self.free_idents_expr(scrutinee, bound, free);
                for arm in arms {
                    let nb = bound.len();
                    self.pat_bind_names(&arm.pat, bound);
                    self.free_idents_expr(&arm.value, bound, free);
                    bound.truncate(nb);
                }
            }
            Expr::Tuple(items) => { for x in items { self.free_idents_expr(x, bound, free); } }
            Expr::Range { start, end } => {
                if let Some(s) = start { self.free_idents_expr(s, bound, free); }
                if let Some(en) = end { self.free_idents_expr(en, bound, free); }
            }
            Expr::UiOp { block, .. } | Expr::Go { block, .. } => self.free_idents_block(block, bound, free),
            _ => {}
        }
    }

    fn binop(&mut self, op: &BinOp, lhs: &Expr, rhs: &Expr) -> String {
        let lt = self.infer(lhs);
        match op {
            BinOp::Add if matches!(lt, RTy::Str) => {
                let a = self.expr(lhs);
                let b = self.expr(rhs);
                return format!("__strcat(&{}, &{})", a, b);
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                let l_is_f = matches!(lt, RTy::F64);
                let r_is_f = matches!(self.infer(rhs), RTy::F64);
                if l_is_f || r_is_f {
                    // 混合 int/f64: int 侧 as f64(宿主 f64 吸收) — 含 Div/Rem(f64 除法)
                    let le = if l_is_f { self.expr(lhs) } else { format!("({}) as f64", self.expr(lhs)) };
                    let re = if r_is_f { self.expr(rhs) } else { format!("({}) as f64", self.expr(rhs)) };
                    return format!("{} {} {}", le, binop_str(op), re);
                }
                let op_s = match op { BinOp::Add => "__add", BinOp::Sub => "__sub", BinOp::Mul => "__mul", BinOp::Div => "__div", _ => "__rem" };
                return format!("{}({}, {})", op_s, self.expr(lhs), self.expr(rhs));
            }
            BinOp::Shl => return format!("__shl({}, {})", self.expr(lhs), self.expr(rhs)),
            BinOp::Shr => return format!("__shr({}, {})", self.expr(lhs), self.expr(rhs)),
            _ => {}
        }
        format!("{} {} {}", self.expr(lhs), binop_str(op), self.expr(rhs))
    }

    fn assign_emit(&mut self, op: &AssignOp, target: &Expr, value: &Expr) -> String {
        let _ = op;
        // SD-16b: 状态字段赋值目标 = *f(&mut 槽解引用)
        let ts = match target {
            Expr::Ident { name, .. } if self.ui_st_fields.contains(name) => format!("*{}", esc_name(name)),
            _ => self.expr_no_clone(target),
        };
        match op {
            AssignOp::Assign => {
                // 拼接 peephole: x = x + y -> x.push_str(&y)(immutable 拼接 O(n) -> O(y), 语句位等价)
                if let Expr::Binary { op: BinOp::Add, lhs, rhs } = value {
                    if let (Expr::Ident { name: xn, .. }, Expr::Ident { name: ln, .. }) = (&*target, &**lhs) {
                        if xn == ln && matches!(self.infer(lhs), RTy::Str) {
                            let l_raw = self.expr_no_clone(target);
                            return format!("{}.push_str(&{});", l_raw, self.expr(rhs));
                        }
                    }
                }
                // Map 索引赋值: m[k] = v -> insert
                if let Expr::Index { base, index } = target {
                    if matches!(self.infer(base), RTy::Map(_)) {
                        let bs = self.expr_no_clone(base);
                        let ks = self.expr(index);
                        let vs = self.expr(value);
                        return format!("{}.insert({}, {})", bs, ks, vs);
                    }
                }
                let t = self.infer(target);
                let vs = {
                    let vt = self.infer(value);
                    if vt.is_container() && !matches!(vt, RTy::Str) && matches!(value, Expr::Ident { .. }) {
                        format!("{}.clone()", self.expr(value))
                    } else if matches!(value, Expr::Closure { .. }) || self.is_fresh_expr(value) {
                        self.expr(value)
                    } else {
                        // 值语义: 赋值 = 拷贝(仅别名可能时; 新造临时免拷)
                        format!("{}.clone()", self.expr(value))
                    }
                };
                format!("{} = {}", ts, vs)
            }
            AssignOp::AddAssign | AssignOp::SubAssign | AssignOp::MulAssign | AssignOp::DivAssign | AssignOp::RemAssign => {
                let bin_op = match op {
                    AssignOp::AddAssign => BinOp::Add,
                    AssignOp::SubAssign => BinOp::Sub,
                    AssignOp::MulAssign => BinOp::Mul,
                    AssignOp::DivAssign => BinOp::Div,
                    AssignOp::RemAssign => BinOp::Rem,
                    _ => unreachable!("Assign 由上方独立处理"),
                };
                format!("{} = {}", ts, self.binop(&bin_op, target, value))
            }
        }
    }

    fn index_emit(&mut self, base: &Expr, index: &Expr) -> String {
        let bt = self.infer(base);
        let bs = self.expr_no_clone(base);
        // 括号下标 p[(0..4)] 解包(否则 Range 臂接不住)
        let index = match index {
            Expr::Paren(x) => x,
            _ => index,
        };
        if let Expr::Range { start, end } = index {
            let s0 = start.as_ref().map(|e| self.expr(e)).unwrap_or("0i64".into());
            match &bt {
                // Vec 切片 = 子向量拷贝
                RTy::Vec(_) => {
                    let e0 = match end {
                        Some(e) => self.expr(e),
                        None => format!("(({}).len() as i64)", bs),
                    };
                    return format!("__vslice(&{}, {}, {})", bs, s0, e0);
                }
                RTy::Str | RTy::Unknown => {
                    let e0 = match end {
                        Some(e) => self.expr(e),
                        None => format!("__len_s(&{})", bs),
                    };
                    return format!("__substr(&{}, {}, {})", bs, s0, e0);
                }
                _ => {}
            }
        }
        let is = self.expr(index);
        match &bt {
            RTy::Map(_) => format!("__mget(&{}, &{})", bs, is),
            RTy::Str => format!("__char_at(&{}, {})", bs, is),
            RTy::Named(n) if n == "__Val" => format!("__val_idx(&{}, {})", bs, is),
            _ => format!("{}[({}) as usize]", bs, is),
        }
    }

    fn call(&mut self, callee: &Expr, args: &[CallArg]) -> String {
        // 方法调用: x.push(1) 解析为 Call { callee: Field { x, push } }
        if let Expr::Field { base, field, .. } = callee {
            let bt = self.infer(base);
            let _ = &bt;
            return self.method_call(base, field, args);
        }
        // 内建函数
        let callee_s = match callee {
            Expr::Ident { name, .. } => {
                if let Some((en, ar)) = self.variant_of(name) {
                    if ar > 0 {
                        // 递归直边载荷实参 -> Box::new; 其余实参值语义拷贝
                        let pts = self.variant_types.get(name).cloned().unwrap_or_default();
                        let mut vs: Vec<String> = Vec::new();
                        for (i, a) in args.iter().enumerate() {
                            let es0 = self.expr(&a.expr);
                            let es = if self.is_fresh_expr(&a.expr) || es0.ends_with(".clone()") {
                                es0
                            } else {
                                format!("{}.clone()", es0)
                            };
                            let boxed = pts.get(i).map(|pt| match pt {
                                RTy::Named(n) => self.is_boxed_edge(&en, n),
                                _ => false,
                            }).unwrap_or(false);
                            if boxed { vs.push(format!("Box::new({})", es)); } else { vs.push(es); }
                        }
                        return format!("{}::{}({})", en, esc_name(name), vs.join(", "));
                    }
                    return format!("{}::{}", en, esc_name(name));
                }
                if name == "assert" {
                    let c = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                    return format!("assert!({})", c);
                }
                match name.as_str() {
                    "print" => {
                        // print(a, b) -> println!("{}", a.__disp()) 多实参空格连接(与宿主 interp 一致)
                        let mut lit = String::new();
                        let mut ps: Vec<String> = Vec::new();
                        for a in args {
                            if !ps.is_empty() { lit.push(' '); }
                            ps.push(format!("({}).__disp()", self.expr(&a.expr)));
                            lit.push_str("{}");
                        }
                        let mut line = format!("println!({}, ", rust_str_lit(&lit));
                        line.push_str(&ps.join(", "));
                        line.push(')');
                        return line;
                    }
                    "base64_encode" => {
                        let a0 = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        let at = args.first().map(|a| self.infer(&a.expr)).unwrap_or(RTy::Unknown);
                        if matches!(at, RTy::Vec(_)) {
                            return format!("__b64_encode_bytes(&{})", a0);
                        }
                        return format!("__b64_encode_str(&{})", a0);
                    }
                    "base64_decode" => {
                        let a0 = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__b64_decode(&{})", a0);
                    }
                    "to_bytes" => {
                        let a0 = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__to_bytes(&{})", a0);
                    }
                    "json_encode" => {
                        let a0 = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__json_encode_val(&({}).into())", a0);
                    }
                    "json_decode" => {
                        let a0 = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__json_decode(&{})", a0);
                    }
                    "bytes_to_string" => {
                        let b = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__bytes_to_string(&{})", b);
                    }
                    "read_file" => {
                        let p = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__read_file(&{})", p);
                    }
                    "read_line" => return "__read_line()".into(),
                    "now" => return "__now()".into(),
                    "now_ms" => return "__now_ms()".into(),
                    "write_file" => {
                        let p = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        let c = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__write_file(&{}, &{})", p, c);
                    }
                    "append_file" => {
                        let p = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        let c = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__append_file(&{}, &{})", p, c);
                    }
                    "file_exists" => {
                        let p = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__file_exists(&{})", p);
                    }
                    "read_bytes" => {
                        let p = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__read_bytes(&{})", p);
                    }
                    "write_bytes" => {
                        let p = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        let d = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__write_bytes(&{}, &{})", p, d);
                    }
                    "file_list" => {
                        let p = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__file_list(&{})", p);
                    }
                    "sleep" => {
                        let m2 = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__sleep({})", m2);
                    }
                    "env" => {
                        let k = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__env(&{})", k);
                    }
                    // SD-16 UI 原语: 编译产物直接调 Win32 运行时(解释器为无头同构模型)
                    "get_text" => {
                        let h = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__ui_get_text({})", h);
                    }
                    "set_text" => {
                        let h = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        let s = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__ui_set_text({}, &{})", h, s);
                    }
                    "listbox_add" => {
                        let h = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        let s = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__ui_listbox_add({}, &{})", h, s);
                    }
                    "listbox_clear" => {
                        let h = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__ui_listbox_clear({})", h);
                    }
                    "listbox_selected" => {
                        let h = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                        return format!("__ui_listbox_selected({})", h);
                    }
                    // SD-16b: run_ui(<组件名>) → 组件入口函数
                    "run_ui" => {
                        if let Some(a0) = args.first() {
                            if let Expr::Ident { name, .. } = &a0.expr {
                                if self.components.iter().any(|c| &c.name == name) {
                                    return format!("__ui_comp_{}()", name);
                                }
                            }
                        }
                        return "/* run_ui: 无组件实参 */()".into();
                    }
                    _ => esc_name(name),
                }
            }
            Expr::Path(p) => p.segments.iter().map(|s| esc_name(s)).collect::<Vec<_>>().join("::"),
            other => self.expr(other),
        };
        let as_: Vec<String> = args.iter()
            .map(|a| {
                let t = self.infer(&a.expr);
                let base = self.clone_if_container(&a.expr, &t);
                // 值语义: 实参恒拷贝(闭包传指针, 字面量已自持)
                if self.is_fresh_expr(&a.expr) {
                    base
                } else if base.ends_with(".clone()") {
                    base
                } else {
                    format!("{}.clone()", base)
                }
            })
            .collect();
        format!("{}({})", callee_s, as_.join(", "))
    }

    // W54-b: Map.set 值类型冲突扫描 — 同一未注解 Map 混装 >=2 种具体类型 -> __Map<__Val>
    fn scan_map_sets_expr(&mut self, e: &Expr, out: &mut Vec<(String, RTy)>) {
        let empty: Vec<String> = Vec::new();
        self.scan_map_sets_expr_with(e, &empty, out);
    }

    fn scan_map_sets_expr_with(&mut self, e: &Expr, mapnew_lets: &Vec<String>, out: &mut Vec<(String, RTy)>) {
        match e {
            Expr::Call { callee, args, .. } => {
                if let Expr::Field { base, field, .. } = &**callee {
                    if field == "set" && args.len() == 2 {
                        // 无条件收集(扫描时 Let 尚未入变量表, 不能靠 infer 判 Map);
                        // 混装检测按名字聚合, 非容器名的 set 站点不存在于语料
                        if let Expr::Ident { name, .. } = &**base {
                            let vt = self.infer(&args[1].expr);
                            // SD-18: set 值是 Map.new() 变量(扫描期 Unknown)→ 按 Map(Unknown) 记型,
                            // 使嵌套 map 成员与标量成员可判混装(compiler_service d/argm 形态)
                            let vt2 = if matches!(vt, RTy::Unknown) {
                                if let Expr::Ident { name: vn, .. } = &args[1].expr {
                                    if mapnew_lets.contains(vn) { RTy::Map(Box::new(RTy::Unknown)) } else { vt }
                                } else {
                                    vt
                                }
                            } else {
                                vt
                            };
                            out.push((name.clone(), vt2));
                        }
                    }
                    self.scan_map_sets_expr_with(base, mapnew_lets, out);
                }
                for a in args { self.scan_map_sets_expr_with(&a.expr, mapnew_lets, out); }
            }
            Expr::Array(items) => for x in items { self.scan_map_sets_expr_with(x, mapnew_lets, out); },
            Expr::Unary { expr, .. } => self.scan_map_sets_expr_with(expr, mapnew_lets, out),
            Expr::Binary { lhs, rhs, .. } => { self.scan_map_sets_expr_with(lhs, mapnew_lets, out); self.scan_map_sets_expr_with(rhs, mapnew_lets, out); }
            Expr::Assign { target, value, .. } => { self.scan_map_sets_expr_with(target, mapnew_lets, out); self.scan_map_sets_expr_with(value, mapnew_lets, out); }
            Expr::Index { base, index } => { self.scan_map_sets_expr_with(base, mapnew_lets, out); self.scan_map_sets_expr_with(index, mapnew_lets, out); }
            Expr::Field { base, .. } => self.scan_map_sets_expr_with(base, mapnew_lets, out),
            Expr::Try(x) => self.scan_map_sets_expr_with(x, mapnew_lets, out),
            Expr::Paren(x) => self.scan_map_sets_expr_with(x, mapnew_lets, out),
            Expr::Block(b) => self.scan_map_sets_block_with(b, mapnew_lets, out),
            Expr::If(i) => {
                self.scan_map_sets_expr_with(&i.cond, mapnew_lets, out);
                self.scan_map_sets_block_with(&i.then_branch, mapnew_lets, out);
                if let Some(el) = &i.else_branch { self.scan_map_sets_expr_with(el, mapnew_lets, out); }
            }
            Expr::Match { scrutinee, arms, .. } => {
                self.scan_map_sets_expr_with(scrutinee, mapnew_lets, out);
                for arm in arms { self.scan_map_sets_expr_with(&arm.value, mapnew_lets, out); }
            }
            _ => {}
        }
    }

    fn scan_map_sets_block(&mut self, b: &Block, out: &mut Vec<(String, RTy)>) {
        let empty: Vec<String> = Vec::new();
        self.scan_map_sets_block_with(b, &empty, out);
    }

    fn scan_map_sets_block_with(&mut self, b: &Block, mapnew_lets: &Vec<String>, out: &mut Vec<(String, RTy)>) {
        for st in &b.stmts { self.scan_map_sets_stmt_with(st, mapnew_lets, out); }
        if let Some(t) = &b.tail { self.scan_map_sets_expr_with(t, mapnew_lets, out); }
    }

    // SD-18: 收集 `let x = Map.new()` 形态的名字(嵌套 map 成员混装判定用)
    fn scan_mapnew_lets_block(&self, b: &Block, out: &mut Vec<String>) {
        for st in &b.stmts { self.scan_mapnew_lets_stmt(st, out); }
        if let Some(t) = &b.tail { self.scan_mapnew_lets_expr(t, out); }
    }

    fn scan_mapnew_lets_stmt(&self, st: &Stmt, out: &mut Vec<String>) {
        match st {
            Stmt::Let(l) => {
                if let Some(e) = &l.init {
                    if let Pattern::Ident { name, .. } = &l.pat {
                        if let Expr::Call { callee, args, .. } = &**e {
                            if args.is_empty() {
                                if let Expr::Field { base, field, .. } = &**callee {
                                    if field == "new" && matches!(&**base, Expr::Ident { name: bn, .. } if bn == "Map") {
                                        out.push(name.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Stmt::Expr(e) => self.scan_mapnew_lets_expr(e, out),
            Stmt::If(i) => {
                self.scan_mapnew_lets_block(&i.then_branch, out);
                if let Some(el) = &i.else_branch { self.scan_mapnew_lets_expr(el, out); }
            }
            Stmt::While { cond, body, .. } => { self.scan_mapnew_lets_expr(cond, out); self.scan_mapnew_lets_block(body, out); }
            Stmt::For { iter, body, .. } => { self.scan_mapnew_lets_expr(iter, out); self.scan_mapnew_lets_block(body, out); }
            Stmt::Block(bb) => self.scan_mapnew_lets_block(bb, out),
            _ => {}
        }
    }

    fn scan_mapnew_lets_expr(&self, e: &Expr, out: &mut Vec<String>) {
        match e {
            Expr::Block(b) => self.scan_mapnew_lets_block(b, out),
            Expr::If(i) => {
                self.scan_mapnew_lets_block(&i.then_branch, out);
                if let Some(el) = &i.else_branch { self.scan_mapnew_lets_expr(el, out); }
            }
            Expr::Match { arms, .. } => {
                for arm in arms { self.scan_mapnew_lets_expr(&arm.value, out); }
            }
            _ => {}
        }
    }

    fn scan_map_sets_stmt(&mut self, st: &Stmt, out: &mut Vec<(String, RTy)>) {
        let empty: Vec<String> = Vec::new();
        self.scan_map_sets_stmt_with(st, &empty, out);
    }

    fn scan_map_sets_stmt_with(&mut self, st: &Stmt, mapnew_lets: &Vec<String>, out: &mut Vec<(String, RTy)>) {
        match st {
            Stmt::Let(l) => if let Some(e) = &l.init { self.scan_map_sets_expr_with(e, mapnew_lets, out); },
            Stmt::Expr(e) => self.scan_map_sets_expr_with(e, mapnew_lets, out),
            Stmt::Return(Some(e)) => self.scan_map_sets_expr_with(e, mapnew_lets, out),
            Stmt::If(i) => {
                self.scan_map_sets_expr_with(&i.cond, mapnew_lets, out);
                self.scan_map_sets_block_with(&i.then_branch, mapnew_lets, out);
                if let Some(el) = &i.else_branch { self.scan_map_sets_expr_with(el, mapnew_lets, out); }
            }
            Stmt::While { cond, body, .. } => { self.scan_map_sets_expr_with(cond, mapnew_lets, out); self.scan_map_sets_block_with(body, mapnew_lets, out); }
            Stmt::For { iter, body, .. } => { self.scan_map_sets_expr_with(iter, mapnew_lets, out); self.scan_map_sets_block_with(body, mapnew_lets, out); }
            Stmt::TryCatch(t) => { self.scan_map_sets_block_with(&t.try_block, mapnew_lets, out); self.scan_map_sets_block_with(&t.catch_block, mapnew_lets, out); }
            Stmt::Block(b) => self.scan_map_sets_block_with(b, mapnew_lets, out),
            _ => {}
        }
    }

    // 主函数显式返回检测(宿主 CLI: main 有非 Unit 返回值才打印; 裸 return 不算)
    fn body_has_nontrivial_return(&self, b: &Block) -> bool {
        for st in &b.stmts {
            if self.stmt_has_nontrivial_return(st) { return true; }
        }
        if let Some(t) = &b.tail {
            return self.expr_has_nontrivial_return(t);
        }
        false
    }

    fn body_has_any_return(&self, b: &Block) -> bool {
        for st in &b.stmts {
            let hit = match st {
                Stmt::Return(_) => true,
                Stmt::If(i) => self.expr_has_any_return(&i.cond) || self.body_has_any_return(&i.then_branch) || i.else_branch.as_ref().map(|e| self.expr_has_any_return(e)).unwrap_or(false),
                Stmt::While { cond, body, .. } => self.expr_has_any_return(cond) || self.body_has_any_return(body),
                Stmt::For { iter, body, .. } => self.expr_has_any_return(iter) || self.body_has_any_return(body),
                Stmt::Expr(e) | Stmt::Defer(e) => self.expr_has_any_return(e),
                Stmt::TryCatch(t) => self.body_has_any_return(&t.try_block) || self.body_has_any_return(&t.catch_block),
                Stmt::Block(b2) => self.body_has_any_return(b2),
                _ => false,
            };
            if hit { return true; }
        }
        if let Some(t) = &b.tail { return self.expr_has_any_return(t); }
        false
    }

    fn expr_has_any_return(&self, e: &Expr) -> bool {
        match e {
            Expr::Block(b) => self.body_has_any_return(b),
            Expr::If(i) => self.expr_has_any_return(&i.cond) || self.body_has_any_return(&i.then_branch) || i.else_branch.as_ref().map(|el| self.expr_has_any_return(el)).unwrap_or(false),
            Expr::Match { scrutinee, arms, .. } => self.expr_has_any_return(scrutinee) || arms.iter().any(|a| self.expr_has_any_return(&a.value)),
            Expr::Binary { lhs, rhs, .. } => self.expr_has_any_return(lhs) || self.expr_has_any_return(rhs),
            Expr::Assign { target, value, .. } => self.expr_has_any_return(target) || self.expr_has_any_return(value),
            Expr::Call { callee, args, .. } => self.expr_has_any_return(callee) || args.iter().any(|a| self.expr_has_any_return(&a.expr)),
            Expr::Field { base, .. } | Expr::Index { base, .. } | Expr::Unary { expr: base, .. } | Expr::Try(base) | Expr::Paren(base) => self.expr_has_any_return(base),
            Expr::Closure { body, .. } => self.expr_has_any_return(body),
            _ => false,
        }
    }

    fn stmt_has_nontrivial_return(&self, st: &Stmt) -> bool {
        match st {
            // Return(Some) 本身即显式值返回(嵌套表达式扫描无意义)
            Stmt::Return(Some(_)) => true,
            Stmt::Return(None) => false,
            Stmt::If(i) => {
                if self.expr_has_nontrivial_return(&i.cond) { return true; }
                if self.body_has_nontrivial_return(&i.then_branch) { return true; }
                if let Some(el) = &i.else_branch { return self.expr_has_nontrivial_return(el); }
                false
            }
            Stmt::While { cond, body, .. } => self.expr_has_nontrivial_return(cond) || self.body_has_nontrivial_return(body),
            Stmt::For { iter, body, .. } => self.expr_has_nontrivial_return(iter) || self.body_has_nontrivial_return(body),
            Stmt::Expr(e) => self.expr_has_nontrivial_return(e),
            Stmt::TryCatch(t) => self.body_has_nontrivial_return(&t.try_block) || self.body_has_nontrivial_return(&t.catch_block),
            Stmt::Block(b) => self.body_has_nontrivial_return(b),
            _ => false,
        }
    }

    fn expr_has_nontrivial_return(&self, e: &Expr) -> bool {
        match e {
            Expr::Block(b) => self.body_has_nontrivial_return(b),
            Expr::If(i) => {
                if self.expr_has_nontrivial_return(&i.cond) { return true; }
                if self.body_has_nontrivial_return(&i.then_branch) { return true; }
                if let Some(el) = &i.else_branch { return self.expr_has_nontrivial_return(el); }
                false
            }
            Expr::Match { scrutinee, arms, .. } => {
                if self.expr_has_nontrivial_return(scrutinee) { return true; }
                arms.iter().any(|a| self.expr_has_nontrivial_return(&a.value))
            }
            Expr::Binary { lhs, rhs, .. } => self.expr_has_nontrivial_return(lhs) || self.expr_has_nontrivial_return(rhs),
            Expr::Assign { target, value, .. } => self.expr_has_nontrivial_return(target) || self.expr_has_nontrivial_return(value),
            Expr::Call { callee, args, .. } => self.expr_has_nontrivial_return(callee) || args.iter().any(|a| self.expr_has_nontrivial_return(&a.expr)),
            Expr::Field { base, .. } | Expr::Index { base, .. } | Expr::Unary { expr: base, .. } | Expr::Try(base) | Expr::Paren(base) => self.expr_has_nontrivial_return(base),
            Expr::Array(items) | Expr::Tuple(items) => items.iter().any(|x| self.expr_has_nontrivial_return(x)),
            Expr::Closure { body, .. } => self.expr_has_nontrivial_return(body),
            _ => false,
        }
    }

    // W54-e: 形参作函数值调用 — 扫描体内 Call{callee: Ident(形参)} 收集 (形参名, 实参列表)
    fn scan_called_params_expr(&self, e: &Expr, pnames: &[String], out: &mut Vec<(String, Vec<Expr>)>) {
        match e {
            Expr::Call { callee, args, .. } => {
                if let Expr::Ident { name, .. } = &**callee {
                    if pnames.iter().any(|p| p == name) {
                        out.push((name.clone(), args.iter().map(|a| a.expr.clone()).collect()));
                    }
                }
                self.scan_called_params_expr(callee, pnames, out);
                for a in args { self.scan_called_params_expr(&a.expr, pnames, out); }
            }
            Expr::Array(items) => for x in items { self.scan_called_params_expr(x, pnames, out); },
            Expr::StructLit { fields, .. } => for (_f2, fe) in fields { self.scan_called_params_expr(fe, pnames, out); },
            Expr::Unary { expr, .. } => self.scan_called_params_expr(expr, pnames, out),
            Expr::Binary { lhs, rhs, .. } => { self.scan_called_params_expr(lhs, pnames, out); self.scan_called_params_expr(rhs, pnames, out); }
            Expr::Assign { target, value, .. } => { self.scan_called_params_expr(target, pnames, out); self.scan_called_params_expr(value, pnames, out); }
            Expr::Field { base, .. } => self.scan_called_params_expr(base, pnames, out),
            Expr::Index { base, index } => { self.scan_called_params_expr(base, pnames, out); self.scan_called_params_expr(index, pnames, out); }
            Expr::Try(x) => self.scan_called_params_expr(x, pnames, out),
            Expr::Range { start, end } => for x in [start, end].into_iter().flatten() { self.scan_called_params_expr(x, pnames, out); },
            Expr::Block(b) => self.scan_called_params_block(b, pnames, out),
            Expr::If(i) => self.scan_called_params_if(i, pnames, out),
            Expr::Match { scrutinee, arms, .. } => {
                self.scan_called_params_expr(scrutinee, pnames, out);
                for arm in arms { self.scan_called_params_expr(&arm.value, pnames, out); }
            }
            Expr::Closure { body, .. } => self.scan_called_params_expr(body, pnames, out),
            Expr::Paren(x) => self.scan_called_params_expr(x, pnames, out),
            Expr::Tuple(items) => for x in items { self.scan_called_params_expr(x, pnames, out); },
            _ => {}
        }
    }

    fn scan_called_params_block(&self, b: &Block, pnames: &[String], out: &mut Vec<(String, Vec<Expr>)>) {
        for st in &b.stmts { self.scan_called_params_stmt(st, pnames, out); }
        if let Some(t) = &b.tail { self.scan_called_params_expr(t, pnames, out); }
    }

    fn scan_called_params_if(&self, i: &IfExpr, pnames: &[String], out: &mut Vec<(String, Vec<Expr>)>) {
        self.scan_called_params_expr(&i.cond, pnames, out);
        self.scan_called_params_block(&i.then_branch, pnames, out);
        if let Some(el) = &i.else_branch { self.scan_called_params_expr(el, pnames, out); }
    }

    fn scan_called_params_stmt(&self, st: &Stmt, pnames: &[String], out: &mut Vec<(String, Vec<Expr>)>) {
        match st {
            Stmt::Let(l) => if let Some(e) = &l.init { self.scan_called_params_expr(e, pnames, out); },
            Stmt::Expr(e) => self.scan_called_params_expr(e, pnames, out),
            Stmt::Return(Some(e)) => self.scan_called_params_expr(e, pnames, out),
            Stmt::If(i) => self.scan_called_params_if(i, pnames, out),
            Stmt::While { cond, body, .. } => { self.scan_called_params_expr(cond, pnames, out); self.scan_called_params_block(body, pnames, out); }
            Stmt::For { iter, body, .. } => { self.scan_called_params_expr(iter, pnames, out); self.scan_called_params_block(body, pnames, out); }
            Stmt::Defer(e) => self.scan_called_params_expr(e, pnames, out),
            Stmt::TryCatch(t) => { self.scan_called_params_block(&t.try_block, pnames, out); self.scan_called_params_block(&t.catch_block, pnames, out); }
            Stmt::Block(b) => self.scan_called_params_block(b, pnames, out),
            _ => {}
        }
    }

    // 方法调用 base 不做值语义 clone: 变异方法(push/set/insert...)必须作用于绑定本身
    fn expr_no_clone(&mut self, e: &Expr) -> String {
        match e {
            Expr::Ident { name, .. } => self.ident_emit(name),
            // 赋值目标: 索引/字段访问必须保持裸形式(可赋值位)
            Expr::Index { base, index } => self.index_emit(base, index),
            Expr::Field { base, field, .. } => format!("{}.{}", self.expr_no_clone(base), field),
            other => self.expr(other),
        }
    }

    fn method_call(&mut self, base: &Expr, mname: &str, args: &[CallArg]) -> String {
        // SD-16b: db 内建模块(JSONL) — PRELUDE __db_*
        if let Expr::Ident { name, .. } = base {
            if name == "db" {
                let a0 = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                let a1 = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default();
                return match mname {
                    "init" => format!("__db_init(&{})", a0),
                    "query" => format!("__db_query(&{})", a0),
                    "insert" => {
                        let rt = args.get(1).map(|a| self.infer(&a.expr)).unwrap_or(RTy::Unknown);
                        match rt {
                            RTy::Named(t) => {
                                if !self.db_json_targets.contains(&t) { self.db_json_targets.push(t.clone()); }
                                format!("__db_insert(&{}, &__db_json_{}(&{}))", a0, t, a1)
                            }
                            _ => format!("__db_insert(&{}, &format!(\\\"value\\\":\\\"{{}}\\\", ({}).__disp()))", a0, a1),
                        }
                    }
                    "delete" => format!("__db_delete(&{}, &({}).__disp())", a0, a1),
                    _ => format!("/* db 无方法 {} */()", mname),
                };
            }
            // SD-17: http 内建模块(std::net 零依赖)
            if name == "http" {
                let a0 = args.first().map(|a| self.expr(&a.expr)).unwrap_or_default();
                return match mname {
                    "get" => format!("__http_get(&{})", a0),
                    _ => format!("/* http 无方法 {} */()", mname),
                };
            }
        }
        let bt = self.infer(base);
        let bs = self.expr_no_clone(base);
        let a0 = args.first().map(|a| self.expr(&a.expr));
        match (&bt, mname) {
            // SD-18: 动态值遍历(宿主 Value 动态 Map/Vec 语义镜像; json_decode 结果链)
            (RTy::Named(n), "get") if n == "__Val" => format!("__val_get(&{}, &{})", bs, a0.unwrap_or_default()),
            (RTy::Named(n), "unwrap_or") if n == "__Val" => {
                let d = a0.unwrap_or_default();
                // 缺省实参汇入动态值(Empty Map.new() 的 V 无约束点 → turbofish 钉死)
                let d2 = if d.contains("__Map::new()") {
                    d.replace("__Map::new()", "__Val::from(__Map::<__Val>::new())")
                } else {
                    format!("__Val::from({})", d)
                };
                format!("__val_or_v({}, {})", bs, d2)
            }
            (RTy::Named(n), "len") if n == "__Val" => format!("__val_len(&{})", bs),
            (_, "len") => match &bt {
                RTy::Str => format!("__len_s(&{})", bs),
                RTy::Vec(_) => format!("(({}).len() as i64)", bs),
                _ => format!("(({}).len() as i64)", bs),
            },
            // 迭代器管道求和: turbofish 消歧(Item 恒 i64)
            (_, "sum") => match &bt {
                RTy::Vec(e) if matches!(**e, RTy::F64) => format!("({}).sum::<f64>()", bs),
                _ => format!("({}).sum::<i64>()", bs),
            },
            (RTy::Vec(_), "get") => format!("{}.get(({}) as usize).cloned()", bs, a0.unwrap_or_default()),
            // 实参先求值再借用(显式 &mut 无 two-phase)
            (RTy::Vec(_), "push") => format!("{{ let __pv = ({}).clone(); __push(&mut {}, __pv) }}", a0.unwrap_or_default(), bs),
            (RTy::Vec(_), "pop") => format!("__pop(&mut {})", bs),
            (RTy::Vec(_), "set") => {
                let i_s = self.expr(&args[0].expr);
                let v_s = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default();
                format!("{{ let __si = ({}).clone(); let __sv = ({}).clone(); __vset(&mut {}, __si, __sv) }}", i_s, v_s, bs)
            }
            (RTy::Vec(_), "insert") => {
                let i_s = self.expr(&args[0].expr);
                let v_s = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default();
                format!("{{ let __ii = ({}).clone(); let __iv = ({}).clone(); __vinsert(&mut {}, __ii, __iv) }}", i_s, v_s, bs)
            }
            (RTy::Vec(_), "remove") => {
                let i_s = self.expr(&args[0].expr);
                format!("{{ let __ri = ({}).clone(); __vremove(&mut {}, __ri) }}", i_s, bs)
            }
            (RTy::Vec(_), "contains") => format!("{}.contains(&{})", bs, a0.unwrap_or_default()),
            (RTy::Vec(_), "concat") => format!("__vconcat(&{}, &{})", bs, a0.unwrap_or_default()),
            (RTy::Vec(_), "clear") => format!("{{ let mut __v = {}; __v.clear(); __v }}", bs),
            (RTy::Vec(_), "sort") => format!("{{ let mut __v = {}; __vsort(&mut __v); __v }}", bs),
            (RTy::Vec(_), "iter") => format!("{}.iter().cloned()", bs),
            (RTy::Map(_), "new") => "__Map::new()".into(),
            // Map.new() 的 base 推断常为 Unknown(Ident{Map} 无绑定),在此兜住
            (_, "new") => "__Map::new()".into(),
            (RTy::Map(_), "set") => {
                let k = a0.unwrap_or_default();
                let v = args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default();
                let vconv = match &bt { RTy::Map(e2) if Self::is_dyn_val(e2) => format!("({}).into()", v), _ => format!("({}).clone()", v) };
                format!("{}.insert({}.clone(), {})", bs, k, vconv)
            }
            (RTy::Map(_), "get") => format!("{}.get(&{}).cloned()", bs, a0.unwrap_or_default()),
            (RTy::Map(_), "contains") => format!("{}.contains(&{})", bs, a0.unwrap_or_default()),
            (RTy::Map(_), "remove") => format!("{}.remove(&{})", bs, a0.unwrap_or_default()),
            (RTy::Map(_), "keys") => format!("{}.keys()", bs),
            (RTy::Map(_), "values") => format!("{}.values()", bs),
            (RTy::Str, "trim") => format!("{}.trim().to_string()", bs),
            (RTy::Str, "replace") => format!(
                "{}.replace(&{}, &{})",
                bs,
                a0.unwrap_or_default(),
                args.get(1).map(|a| self.expr(&a.expr)).unwrap_or_default()
            ),
            (RTy::Str, "split") => format!(
                "{}.split(&{}).map(String::from).collect::<Vec<String>>()",
                bs,
                a0.unwrap_or_default()
            ),
            (RTy::Str, "contains") => format!("{}.contains(&{})", bs, a0.unwrap_or_default()),
            (RTy::Str, "starts_with") => format!("{}.starts_with(&{})", bs, a0.unwrap_or_default()),
            (RTy::Str, "ends_with") => format!("{}.ends_with(&{})", bs, a0.unwrap_or_default()),
            (RTy::Str, "to_i32") | (RTy::Str, "to_i64") => {
                format!("{}.trim().parse::<i64>().unwrap_or(0)", bs)
            }
            (RTy::I64, "to_f64") => format!("(({}) as f64)", bs),
            (RTy::I64, "to_i32") | (RTy::I64, "to_i64") => format!("({})", bs),
            (RTy::F64, "to_i32") | (RTy::F64, "to_i64") => format!("(({}) as i64)", bs),
            (RTy::F64, "to_f64") => format!("{}", bs),
            (RTy::F64, "len") => format!("(({}).to_string().len() as i64)", bs),
            (RTy::Str, "to_f64") => format!("{}.trim().parse::<f64>().unwrap_or(0.0)", bs),
            // SD-16b: Unknown 接收者(推断链未达, 如 unwrap_or 链后的 String)按宿主 display 语义解析
            (_, "to_i32") | (_, "to_i64") if matches!(bt, RTy::Unknown) => {
                format!("({}).__disp().trim().parse::<i64>().unwrap_or(0)", bs)
            }
            (_, "to_f64") if matches!(bt, RTy::Unknown) => {
                format!("({}).__disp().trim().parse::<f64>().unwrap_or(0.0)", bs)
            }
            (RTy::Str, "codepoint_at") => format!(
                "{}.chars().nth(({}) as usize).map(|c| c as i64).unwrap_or(0)",
                bs,
                a0.unwrap_or_default()
            ),
            (_, "clone") => format!("{}.clone()", bs),
            _ => {
                let arg_s: Vec<String> = args.iter().map(|a| self.expr(&a.expr)).collect();
                format!("{}.{}({})", bs, mname, arg_s.join(", "))
            }
        }
    }

    fn fstr(&mut self, s: &str) -> String {
        // f-string 插值: {expr} -> format!("lit", e1.__disp(), ...) 与宿主 eval_fmt 同规则
        // raw_lit: 未转义字面量(无插值时用); esc_lit: 花括号已转义(有插值时用),占位符保持裸 {}
        let mut raw_lit = String::new();
        let mut esc_lit = String::new();
        let mut parts: Vec<String> = Vec::new();
        let mut rest = s;
        while let Some(start) = rest.find('{') {
            let chunk = &rest[..start];
            raw_lit.push_str(chunk);
            esc_lit.push_str(&chunk.replace('{', "{{").replace('}', "}}"));
            let after = &rest[start + 1..];
            match after.find('}') {
                Some(end) => {
                    let expr_src = &after[..end];
                    if let Some(expr) = crate::parser::parse_expression_str(expr_src) {
                        parts.push(format!("({}).__disp()", self.expr(&expr)));
                        raw_lit.push('{');
                        raw_lit.push_str(expr_src);
                        raw_lit.push('}');
                        esc_lit.push_str("{}");
                    } else {
                        // 解析失败按字面量保留(与宿主一致)
                        raw_lit.push('{');
                        raw_lit.push_str(expr_src);
                        raw_lit.push('}');
                        esc_lit.push_str("{{");
                        esc_lit.push_str(expr_src);
                        esc_lit.push_str("}}");
                    }
                    rest = &after[end + 1..];
                }
                None => {
                    let chunk = &rest[start..];
                    raw_lit.push_str(chunk);
                    esc_lit.push_str(&chunk.replace('{', "{{").replace('}', "}}"));
                    rest = "";
                    break;
                }
            }
        }
        raw_lit.push_str(rest);
        esc_lit.push_str(&rest.replace('{', "{{").replace('}', "}}"));
        if parts.is_empty() {
            return format!("{}.to_string()", rust_str_lit(&raw_lit));
        }
        format!("format!({}, {})", rust_str_lit(&esc_lit), parts.join(", "))
    }

    fn if_expr(&mut self, i: &IfExpr) -> String {
        let mut out = format!("if {} {{ ", self.expr(&i.cond));
        for st in &i.then_branch.stmts {
            out.push_str(&self.stmt(st, 0));
            out.push(' ');
        }
        if let Some(t) = &i.then_branch.tail {
            out.push_str(&self.expr(t));
            out.push(' ');
        }
        out.push('}');
        if let Some(e) = &i.else_branch {
            out.push_str(" else ");
            match &**e {
                Expr::Block(b) => {
                    out.push_str("{ ");
                    for st in &b.stmts {
                        out.push_str(&self.stmt(st, 0));
                        out.push(' ');
                    }
                    if let Some(t) = &b.tail {
                        out.push_str(&self.expr(t));
                        out.push(' ');
                    }
                    out.push('}');
                }
                Expr::If(inner) => out.push_str(&self.if_expr(inner)),
                other => out.push_str(&self.expr(other)),
            }
        }
        out
    }

    // 新造临时判定: Call/Binary/字面量/构造等结果无别名, 拷贝纯属浪费(性能)
    fn is_fresh_expr(&self, e: &Expr) -> bool {
        match e {
            Expr::Call { .. } | Expr::Binary { .. } | Expr::Unary { .. } | Expr::StructLit { .. }
            | Expr::FmtStr(_) | Expr::Str(_) | Expr::Int(_) | Expr::Float(_) | Expr::Bool(_)
            | Expr::Array(_) | Expr::Tuple(_) | Expr::Closure { .. } | Expr::Range { .. } => true,
            Expr::Paren(x) => self.is_fresh_expr(x),
            _ => false,
        }
    }

    // match 检察体发射: 容器/枚举/结构体一律拷贝(值语义), 其他裸发
    fn match_scrutinee(&mut self, scrutinee: &Expr, st: &RTy) -> String {
        let base = self.clone_if_container(scrutinee, st);
        if base.ends_with(".clone()") {
            base
        } else if matches!(st, RTy::Vec(_) | RTy::Map(_) | RTy::Named(_) | RTy::Str | RTy::Opt(_) | RTy::Res(_, _)) {
            format!("({}).clone()", base)
        } else {
            base
        }
    }

    // stmt_mode: match 作语句(值丢弃) — 臂体块走 Stmt 位,裸表达式臂包成分号块
    fn match_expr(&mut self, scrutinee: &Expr, arms: &[MatchArm], stmt_mode: bool) -> String {
        let st = self.infer(scrutinee).unboxed();
        let enum_name = match &st {
            RTy::Named(n) => n.clone(),
            _ => String::new(),
        };
        // 宿主语义: match 检察体 = 值拷贝(枚举臂内解构 move 不影响源)
        let mut out = format!("match {} {{", self.match_scrutinee(scrutinee, &st));
        for arm in arms {
            // 模式绑定类型注册(Some(c)/Ok(v)/具名变体/结构体解构); BoxedT 剥箱
            self.register_pattern_binds(&arm.pat, &st.unboxed());
            let (pat, pat_lets) = self.pattern2(&arm.pat, &enum_name);
            if let Some(_dead) = pat.strip_prefix("__DEAD::") {
                // 假臂: 字段绑定以 String 注入(永不匹配,但臂体可编译); 语句位同样适用
                let bnames = match &arm.pat {
                    crate::ast::Pattern::Variant { fields, .. } => fields.iter().filter_map(|f| match f {
                        crate::ast::Pattern::Ident { name, .. } if name != "_" => Some(name.clone()),
                        _ => None,
                    }).collect::<Vec<String>>(),
                    _ => Vec::new(),
                };
                let mut body = self.expr(&arm.value);
                let lets: Vec<String> = bnames.iter().map(|b| format!("let {}: String = String::new();", esc_name(b))).collect();
                body = format!("{{ {} {} {} }}", pat_lets.join(" "), lets.join(" "), body);
                out.push_str(&format!(" _ if false => {},", body));
                continue;
            }
            if stmt_mode {
                // 语句位 match: 臂值归 ()(宿主语句位 match 丢弃臂值,臂间可异型)
                let body = match &arm.value {
                    Expr::Block(b) => {
                        let inner = self.block(b, 0, BlockMode::Stmt);
                        format!("{{ {} {} }}", pat_lets.join(" "), inner.trim_end())
                    }
                    other => format!("{{ {} {}; }}", pat_lets.join(" "), self.expr(other)),
                };
                out.push_str(&format!(" {} => {},", pat, body));
                continue;
            }
            let body = self.expr(&arm.value);
            if pat_lets.is_empty() {
                out.push_str(&format!(" {} => {},", pat, body));
            } else {
                out.push_str(&format!(" {} => {{ {} {} }},", pat, pat_lets.join(" "), body));
            }
        }
            // W34 缺臂语义对齐: 用户枚举无通配且未覆盖全部变体 -> 补 panic 臂(宿主/C 路同款运行时 panic)
            if let RTy::Named(en2) = &st {
                if let Some(variants) = self.enums.get(en2).cloned() {
                    let mut has_wild = false;
                    let mut covered: Vec<String> = Vec::new();
                    for arm in arms {
                        match &arm.pat {
                            crate::ast::Pattern::Wildcard => has_wild = true,
                            crate::ast::Pattern::Ident { name, .. } => { if name == "_" { has_wild = true; } else { covered.push(name.clone()); } }
                            crate::ast::Pattern::Variant { name, .. } => covered.push(name.clone()),
                            _ => {}
                        }
                    }
                    if !has_wild {
                        let missing: Vec<String> = variants.iter().filter(|(v, _)| !covered.contains(v)).map(|(v, _)| v.clone()).collect();
                        if !missing.is_empty() {
                            out.push_str(&format!(" _ => {{ eprintln!(\"match \u{7f3a}\u{81c2}: {}::{}\"); std::process::exit(101); }}, ", en2, missing.join(",")));
                        }
                    }
                }
            }
        out.push_str(" }");
        out
    }

    // 模式绑定的类型注册: 让臂体内的绑定拥有正确推断类型
    fn register_pattern_binds(&mut self, p: &Pattern, scrutinee_ty: &RTy) {
        match p {
            Pattern::Ident { name, .. } => {
                if name != "_" { self.set_var(name, scrutinee_ty.clone()); }
            }
            Pattern::Variant { name, fields } => {
                // std 容器变体
                if name == "Some" || name == "Ok" {
                    let elem = match scrutinee_ty {
                        RTy::Opt(t) => (**t).clone(),
                        RTy::Res(a, _) => (**a).clone(),
                        _ => RTy::Unknown,
                    };
                    if let Some(f0) = fields.first() { self.register_pattern_binds(f0, &elem); }
                    return;
                }
                if name == "Err" {
                    let elem = match scrutinee_ty {
                        RTy::Res(_, b) => (**b).clone(),
                        _ => RTy::Unknown,
                    };
                    if let Some(f0) = fields.first() { self.register_pattern_binds(f0, &elem); }
                    return;
                }
                // 具名变体: 载荷类型注册表; 递归直边载荷 -> BoxedT(Rust 侧绑定是指针)
                if let Some(pts) = self.variant_types.get(name).cloned() {
                    let owner = self.variant_of(name).map(|(e2, _)| e2).unwrap_or_default();
                    for (f, t) in fields.iter().zip(pts) {
                        let t2 = match &t {
                            RTy::Named(n) if self.is_boxed_edge(&owner, n) => RTy::BoxedT(Box::new(t.clone())),
                            _ => t,
                        };
                        self.register_pattern_binds(f, &t2);
                    }
                    return;
                }
                // 结构体位置解构
                if let Some(fs) = self.structs.get(name).cloned() {
                    for (f, (_fn2, ft)) in fields.iter().zip(fs) {
                        self.register_pattern_binds(f, &ft);
                    }
                }
            }
            Pattern::Path(_) | Pattern::Wildcard | Pattern::Lit(_) => {}
        }
    }

    fn pattern(&mut self, p: &Pattern, enum_name: &str) -> String {
        let (s, lets) = self.pattern2(p, enum_name);
        debug_assert!(lets.is_empty(), "顶层 pattern() 不应产生解构链");
        s
    }

    // 模式发射 v2: 返回 (模式串, 前置 let-else 解构语句)。
    // Box 载荷槽上的复杂子模式(Box 无法在模式位解引用) -> 绑定 __bxN + (*x).clone() let-else 链(W54-a)
    fn pattern2(&mut self, p: &Pattern, enum_name: &str) -> (String, Vec<String>) {
        match p {
            Pattern::Wildcard => ("_".into(), Vec::new()),
            Pattern::Ident { name, .. } => {
                if name == "_" {
                    ("_".into(), Vec::new())
                } else if enum_name.is_empty() {
                    match self.variant_of(name) {
                        Some((en, _)) => (format!("{}::{}", en, esc_name(name)), Vec::new()),
                        None => (esc_name(name), Vec::new()),
                    }
                } else {
                    (format!("{}::{}", enum_name, esc_name(name)), Vec::new())
                }
            }
            Pattern::Variant { name, fields } => {
                // 结构体位置解构: AEntry(k, v) -> AEntry { key: k, value: v }
                if (enum_name.is_empty() || enum_name == name) && self.structs.contains_key(name) {
                    let fnames: Vec<String> = self.structs[name].iter().map(|(n, _)| n.clone()).collect();
                    if fnames.len() == fields.len() {
                        let ps: Vec<String> = fields.iter().zip(fnames)
                            .map(|(f, n)| format!("{}: {}", n, self.pattern2(f, "").0)).collect();
                        return (format!("{} {{ {} }}", esc_name(name), ps.join(", ")), Vec::new());
                    }
                }
                // std 容器变体模式直通(绑定字段必须保留)
                if matches!(name.as_str(), "Some" | "None" | "Ok" | "Err") {
                    if name == "None" || fields.is_empty() {
                        return (esc_name(name), Vec::new());
                    }
                    // String 载荷槽的字符串字面量模式 -> 绑定+臂级守卫(Rust 无 String 字面量模式)
                    let mut ps: Vec<String> = Vec::new();
                    let mut guards: Vec<String> = Vec::new();
                    for f in fields {
                        if let Pattern::Lit(Expr::Str(sv)) = f {
                            let bind = format!("__sl{}", self.tmp_n);
                            self.tmp_n += 1;
                            ps.push(bind.clone());
                            guards.push(format!("{} == {}", bind, rust_str_lit(sv)));
                        } else {
                            ps.push(self.pattern2(f, "").0);
                        }
                    }
                    let pat_s = format!("{}({})", esc_name(name), ps.join(", "));
                    if guards.is_empty() {
                        return (pat_s, Vec::new());
                    }
                    return (format!("{} if {}", pat_s, guards.join(" && ")), Vec::new());
                }
                let known = match self.variant_of(name) {
                    Some((e2, _)) => format!("{}::", e2),
                    None => if enum_name.is_empty() { String::new() } else { format!("{}::", enum_name) },
                };
                if known.is_empty() {
                    return (format!("__DEAD::{}", name), Vec::new());
                }
                if fields.is_empty() {
                    (format!("{}{}", known, esc_name(name)), Vec::new())
                } else {
                    // 载荷类型(BoxedT = 递归直边槽)
                    let pts = self.variant_types.get(name).cloned().unwrap_or_default();
                    let owner = self.variant_of(name).map(|(e2, _)| e2).unwrap_or_default();
                    let mut parts: Vec<String> = Vec::new();
                    let mut lets: Vec<String> = Vec::new();
                    let mut guards: Vec<String> = Vec::new();
                    for (i, (f, pt)) in fields.iter().zip(pts.iter()).enumerate() {
                        // String 载荷槽的字符串字面量模式 -> 绑定+臂级守卫
                        if let Pattern::Lit(Expr::Str(sv)) = f {
                            let bind = format!("__sl{}", self.tmp_n);
                            self.tmp_n += 1;
                            parts.push(bind.clone());
                            guards.push(format!("{} == {}", bind, rust_str_lit(sv)));
                            continue;
                        }
                        let boxed = match pt {
                            RTy::Named(n2) => self.is_boxed_edge(&owner, n2),
                            _ => false,
                        };
                        let complex = !matches!(f, Pattern::Ident { .. } | Pattern::Wildcard);
                        if boxed && complex {
                            // Box 槽位复杂子模式: 绑定 + let-else 解构(值语义 clone)
                            let bind = format!("__bx{}", self.tmp_n);
                            self.tmp_n += 1;
                            parts.push(bind.clone());
                            let sub_en = match pt { RTy::Named(n2) => n2.clone(), _ => String::new() };
                            let (sub_pat, sub_lets) = self.pattern2(f, &sub_en);
                            lets.push(format!("let {} = (*{}).clone() else {{ unreachable!() }};", sub_pat, bind));
                            lets.extend(sub_lets);
                        } else {
                            let (s, l) = self.pattern2(f, "");
                            parts.push(s);
                            lets.extend(l);
                        }
                    }
                    let pat_s = format!("{}{}({})", known, esc_name(name), parts.join(", "));
                    if guards.is_empty() {
                        (pat_s, lets)
                    } else {
                        (format!("{} if {}", pat_s, guards.join(" && ")), lets)
                    }
                }
            }
            Pattern::Lit(e) => {
                match e {
                    // 字符串模式位必须裸字面量(.to_string() 是表达式)
                    Expr::Str(s2) => (rust_str_lit(s2), Vec::new()),
                    Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) => (self.expr(e), Vec::new()),
                    // 复杂模式(宿主运行时求值) -> 绑定+相等守卫
                    _ => (format!("__pl if __pl == {}", self.expr(e)), Vec::new()),
                }
            }
            Pattern::Path(p) => (format!("{}::{}", enum_name, p.segments.join("::")), Vec::new()),
        }
    }
}
fn binop_str(op: &BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-", 
        BinOp::Mul => "*",
        BinOp::Div => "/", 
        BinOp::Rem => "%", 
        BinOp::Eq => "==",
        BinOp::Ne => "!=", 
        BinOp::Lt => "<",
        BinOp::Le => "<=", 
        BinOp::Gt => ">",
        BinOp::Ge => ">=", 
        BinOp::And => "&&",
        BinOp::Or => "||", 
        BinOp::BitAnd => "&", 
        BinOp::BitOr => "|", 
        BinOp::BitXor => "^", 
        BinOp::Shl => "<<", 
        BinOp::Shr => ">>", 
        BinOp::Range => "..", 
    }
}

// 自由包装器:main.rs 的 rust 子命令入口(与同名方法共存,命名空间不同)
pub fn emit_program(p: &Program) -> String {
    let mut e = Emitter::new();
    e.emit_program(p)
}
