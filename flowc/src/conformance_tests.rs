//! Conformance 负向诊断集 + Value Aine/Summary API 级断言（M2 · cargo test）。
//!
//! 与 conformance/*.aine（正向行为集，aine test 运行）互补：
//! 这里覆盖"错误程序必须被拒绝且报错可理解"与"值流摘要的机器可读契约"。

#[cfg(test)]
mod tests {
    use crate::diagnostics::codes;
    use crate::lexer::Lexer;
    use crate::parser::Parser;
    use crate::resolve::Resolver;
    use crate::typeck::TypeChecker;
    use crate::valueal::{size_class, ty_is_copy, SizeClass, ValueFlow};

    /// 完整前端流水线（无模块内联），返回 (词法, 解析, 类型检查)。
    fn front(src: &str) -> (crate::lexer::Lexed, crate::resolve::Resolved, crate::typeck::TypeckResult) {
        let lexed = Lexer::new(src).lex();
        let parsed = Parser::new(&lexed.tokens, "conf.aine").parse_program();
        let program = parsed.program.unwrap();
        let resolved = Resolver::new(&lexed.tokens).resolve(&program);
        let typeck = TypeChecker::new(&resolved.program, &resolved.resolution, &lexed.tokens).check();
        (lexed, resolved, typeck)
    }

    fn codes_of(src: &str) -> Vec<String> {
        let (_, _, t) = front(src);
        t.diagnostics
            .diagnostics
            .iter()
            .map(|d| d.code.to_string())
            .collect()
    }

    // ---- 负向集: 错误程序必须被拒绝，且错误码稳定 ----

    #[test]
    fn neg_let_type_mismatch_rejected() {
        let cs = codes_of("fn main() {\n    let x: i32 = \"oops\"\n    print(x)\n}");
        assert!(cs.iter().any(|c| c == codes::LET_TYPE_MISMATCH), "codes: {:?}", cs);
    }

    #[test]
    fn neg_arg_count_mismatch_rejected() {
        let cs = codes_of("fn add(a: i32, b: i32) -> i32 {\n    return a + b\n}\nfn main() {\n    print(add(1))\n}");
        assert!(cs.iter().any(|c| c == codes::ARG_COUNT_MISMATCH), "codes: {:?}", cs);
    }

    #[test]
    fn neg_undefined_name_with_suggestion() {
        let (_, r, _) = front("fn greet() {\n    print(\"hi\")\n}\nfn main() {\n    greet2()\n}");
        let d = r
            .diagnostics
            .diagnostics
            .iter()
            .find(|d| d.code == codes::UNDEFINED_NAME)
            .expect("应有 N3001");
        let sug = d.suggestion.clone().unwrap_or_default();
        assert!(sug.contains("greet"), "建议应含 did-you-mean: {}", sug);
    }

    #[test]
    fn neg_non_bool_condition_rejected() {
        let cs = codes_of("fn main() {\n    if 1 {\n        print(\"x\")\n    }\n}");
        assert!(cs.iter().any(|c| c == codes::NON_BOOL_CONDITION), "codes: {:?}", cs);
    }

    #[test]
    fn neg_unknown_field_rejected() {
        let cs = codes_of("struct P {\n    x: i32,\n}\nfn main() {\n    let p = P { x: 1, y: 2 }\n    print(p.x)\n}");
        assert!(
            cs.iter().any(|c| c == codes::DUPLICATE_FIELD || c == codes::UNKNOWN_FIELD),
            "多余字段应报 T3006/T3009: {:?}",
            cs
        );
    }

    #[test]
    fn neg_good_program_clean() {
        let (_, _, t) = front("fn f(n: i32) -> i32 {\n    return n * 2\n}\nfn main() {\n    print(f(21))\n}");
        assert!(!t.diagnostics.has_errors(), "正确程序不应有错误: {:?}", t.diagnostics.diagnostics);
    }

    // ---- Value Aine / Summary 子集: 摘要的机器可读契约 ----

    const VF_SRC: &str = "\
fn total(v: Vec<i32>) -> i32 {
    let mut t = 0
    let mut i = 0
    while i < v.len() {
        t += v[i]
        i += 1
    }
    return t
}
fn name_of(n: i32) -> String {
    return f\"n={n}\"
}
fn main() {
    let v = [1, 2, 3]
    print(total(v))
    print(name_of(7))
}";

    #[test]
    fn va_summaries_cover_all_fns() {
        let (lexed, resolved, typeck) = front(VF_SRC);
        let vf = ValueFlow::new(&resolved.program, &resolved.resolution, &typeck, &lexed.tokens).analyze();
        for name in ["total", "name_of", "main"] {
            assert!(vf.summaries.contains_key(name), "缺少 {} 的函数摘要", name);
        }
    }

    #[test]
    fn va_summary_param_types_and_purity() {
        let (lexed, resolved, typeck) = front(VF_SRC);
        let vf = ValueFlow::new(&resolved.program, &resolved.resolution, &typeck, &lexed.tokens).analyze();
        let total = &vf.summaries["total"];
        assert_eq!(total.params.len(), 1);
        assert_eq!(total.params[0].ty.display(), "Vec<i32>");
        assert!(total.params[0].name == "v");
        assert!(!total.has_tasks, "纯函数不产生任务");
        assert!(!total.writes_state, "纯函数不写全局状态");
        assert!(total.ret.is_some(), "有返回值函数的摘要应带返回来源");
        let main = &vf.summaries["main"];
        assert!(main.params.is_empty(), "main 无参");
    }

    #[test]
    fn va_vir_present() {
        let (lexed, resolved, typeck) = front(VF_SRC);
        let vf = ValueFlow::new(&resolved.program, &resolved.resolution, &typeck, &lexed.tokens).analyze();
        assert!(vf.vfns.len() >= 3, "每个函数应有 VIR: {:?}", vf.vfns.iter().map(|v| v.name.clone()).collect::<Vec<_>>());
        for v in &vf.vfns {
            assert!(!v.nodes.is_empty(), "{} 的 VIR 节点不应为空", v.name);
        }
    }

    #[test]
    fn va_no_ownership_errors_on_conforming_program() {
        let (lexed, resolved, typeck) = front(VF_SRC);
        let vf = ValueFlow::new(&resolved.program, &resolved.resolution, &typeck, &lexed.tokens).analyze();
        assert!(!vf.diagnostics.has_errors(), "值语义合规程序不应有所有权错误: {:?}", vf.diagnostics.diagnostics);
    }

    #[test]
    fn va_copy_and_size_classification() {
        // 类型分类契约: 标量为 Copy/Cheap; Vec/String 为所有权类型
        assert!(ty_is_copy(&crate::typeck::Ty::I32));
        assert!(ty_is_copy(&crate::typeck::Ty::Bool));
        assert!(!ty_is_copy(&crate::typeck::Ty::Str));
        assert!(!ty_is_copy(&crate::typeck::Ty::Vec(Box::new(crate::typeck::Ty::I32))));
        assert_eq!(size_class(&crate::typeck::Ty::I32), SizeClass::Cheap);
    }

    // ---- SD-16: ui{} 发射冒烟 — 控件构造/句柄注入/回调包装进产物 ----

    #[test]
    fn rust_emit_uiwidgets_ui_runtime() {
        let path: std::path::PathBuf = [env!("CARGO_MANIFEST_DIR"), "examples", "uiwidgets.aine"].iter().collect();
        let src = std::fs::read_to_string(&path).unwrap();
        let lexed = Lexer::new(&src).lex();
        let parsed = Parser::new(&lexed.tokens, "uiwidgets.aine").parse_program();
        let program = parsed.program.unwrap();
        let gen = crate::rust_emit::emit_program(&program);
        assert!(gen.contains("__ui_window_new"), "缺 Window 构造");
        assert!(gen.contains("__ui_input_new"), "缺 Input 构造");
        assert!(gen.contains("__ui_listbox_new"), "缺 List 构造");
        assert!(gen.contains("__ui_text_new"), "缺 Text 构造");
        assert!(gen.contains("__ui_get_text"), "缺 get_text 映射");
        assert!(gen.contains("__ui_listbox_add"), "缺 listbox_add 映射");
        // 句柄注入: Input 第二参 / List 首参 = 具名 @global
        assert!(gen.contains("*__g_entry() = __ui_input_new"), "entry 句柄注入");
        assert!(gen.contains("*__g_list() = __ui_listbox_new"), "list 句柄注入");
        // 回调包装 + 登记 + 运行
        assert!(gen.contains("extern \"C\" fn __cb_on_add()"), "缺 __cb_on_add 包装");
        assert!(gen.contains("__ui_on(\"on_add\", __cb_on_add);"), "缺回调登记");
        assert!(gen.contains("__ui_run();"), "缺 __ui_run");
    }

    // ---- SD-16b: 项级组件发射冒烟 — 状态结构/render thunk/db 序列化器按需发放 ----

    #[test]
    fn rust_emit_account_book_component() {
        let path: std::path::PathBuf = [env!("CARGO_MANIFEST_DIR"), "examples", "account_book.aine"].iter().collect();
        let src = std::fs::read_to_string(&path).unwrap();
        let lexed = Lexer::new(&src).lex();
        let parsed = Parser::new(&lexed.tokens, "account_book.aine").parse_program();
        let program = parsed.program.unwrap();
        let gen = crate::rust_emit::emit_program(&program);
        assert!(gen.contains("struct __St_AccountBook"), "缺状态结构");
        assert!(gen.contains("fn __st_AccountBook()"), "缺状态访问器");
        assert!(gen.contains("extern \"C\" fn __ui_render_AccountBook()"), "缺渲染 thunk");
        assert!(gen.contains("fn __ui_comp_AccountBook()"), "缺组件入口");
        assert!(gen.contains("let records = &mut st.records;"), "缺状态槽序言");
        assert!(gen.contains("__ui_sync_AccountBook()"), "缺 bind 同步调用");
        // db 序列化器按需: Record 被 db.insert 引用 → 发放; 未引用 struct → 不发
        assert!(gen.contains("fn __db_json_Record("), "缺 Record 序列化器");
        assert!(gen.contains("__db_insert(&\"records\".to_string(), &__db_json_Record"), "缺 insert 分派");
        assert!(gen.contains("__db_query(&"), "缺 query 分派");
        assert!(!gen.contains("fn __db_json_JsonValue"), "未引用 struct 不应发序列化器");
        // 匿名回调站点(添加/删除) + 捕获结构(删除捕获 r)
        assert!(gen.contains("extern \"C\" fn AccountBook_s0(cap: usize)"), "缺匿名回调站点");
        assert!(gen.contains("__Cap_AccountBook_1 { r: "), "缺删除按钮捕获");
        // Row 容器
        assert!(gen.contains("__ui_row_begin(__ui_root());"), "缺行布局");
    }

    // ---- SD-17: build-rust / http / go{} 真线程 发射冒烟 ----

    #[test]
    fn rust_emit_sd17_http_and_go_threads() {
        let src = concat!(
            "fn work(n: i32) {\n",
            "    print(n)\n",
            "}\n",
            "fn main() {\n",
            "    let count = 7\n",
            "    let tag = \"t\"\n",
            "    go { work(count) }\n",
            "    let r = http.get(\"http://127.0.0.1:1/x\")\n",
            "    print(tag)\n",
            "}"
        );
        let lexed = Lexer::new(src).lex();
        let parsed = Parser::new(&lexed.tokens, "netgo.aine").parse_program();
        let gen = crate::rust_emit::emit_program(&parsed.program.unwrap());
        // go{} 真线程: 快照捕获元组 + spawn
        assert!(gen.contains("let __go_c = (count.clone());"), "缺 go 快照捕获");
        assert!(gen.contains("__go_spawn(Box::new(move || {"), "缺 spawn");
        assert!(gen.contains("let (count) = __go_c;"), "缺捕获解构");
        // http.get → __http_get, ? 解包链
        assert!(gen.contains("__http_get(&"), "缺 http 分派");
        // main 尾 join(独立语句块包裹)
        assert!(gen.contains("__go_join_all();"), "缺 join 收敛");
        assert!(gen.contains("    }\n    __go_join_all();"), "join 需独立块防尾表达式撞号");
    }

    #[test]
    fn rust_emit_unit_main_join_wrapped() {
        // Unit main + 尾表达式: join 须独立块(此前回归: expected ;, found __go_join_all)
        let src = "fn main() {\n    let a = 1\n    print(a)\n}";
        let lexed = Lexer::new(src).lex();
        let parsed = Parser::new(&lexed.tokens, "u.aine").parse_program();
        let gen = crate::rust_emit::emit_program(&parsed.program.unwrap());
        assert!(gen.contains("__go_join_all();"), "缺 join");
        // join 前必须有一个独立块关闭(防止裸尾表达式撞号)
        assert!(gen.contains("    }\n    __go_join_all();"), "join 未包裹独立块");
    }
}
