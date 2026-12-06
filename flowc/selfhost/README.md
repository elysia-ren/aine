# selfhost/ —— 用 Aine 写的 Rust 后端(M6 真自举)

`aine run selfhost/arust.aine <输入.aine> <输出.rs>` → rustc → 运行,其 stdout 必须与宿主解释器逐字节一致。

**验收口径 = 行为等价**(宿主是 ground truth)。不要求与 D16(`src/rust_emit.rs`)的 `.rs` 字节一致 —— D16 的内部口味(多重克隆、助手命名、PRELUDE 排版)不复刻;只有「不做就编不过」的语义才必须对齐。

## 文件

| 文件 | 说明 |
|---|---|
| `arust.aine` | 驱动 + 共享 AST 定义(EField/EIdent/SDef… 与归档自举链同形) |
| `aremit.aine` | **Rust 发射器主体**(本次新写) |
| `arlex.aine` / `arparse.aine` / `arstr.aine` / `arcollect.aine` / `artype.aine` | 前端副本,复制自 `_archive/c-backend/`,**与归档解耦**(归档保持冻结) |

## 里程碑

| 阶段 | 范围 | 状态 |
|---|---|---|
| A1 | 标量字面量 / let·var / 赋值(含复合) / 四则比较 / f-string / print / fn 调用 / if·else / while / for..range / return / 块尾表达式 | ✅ hello + fib |
| A2 | struct/enum/match/Default/`__Disp` / 未注解返回型推断 / Vec·Map 方法面 / 闭包 desugar | 计划中 |
| B | 非 UI 全语料(动态容器 `__Val` / `?` 传播 / 契约槽) | 计划中 |
| C | `arust` 编译自身(fixpoint: rustc 二次产物行为一致) | 计划中 |

门禁:`python conformance/selfhost_diff.py`(白名单见脚本内 `WHITELIST`)。

## 写 Aine 编译器的硬约束(踩过的坑)

1. **f-string 里不能写字面花括号** —— `f"{a} {{"` 非法。结构化代码一律用普通字符串拼接 `"{"`/`"}"`;f-string 只放纯标量插值。
2. **`Vec` / struct 没有 `.clone()` 方法** —— Aine 是值语义,传参与赋值自动拷贝;显式 `.clone()` 报 T3012。
3. **`Vec.contains(x)` 在宿主返回 `nil`**(尚未实现),判定要在 Aine 侧线性扫描。
4. 不用 `?` 传播(D16 下是 unwrap-or-exit)、不用 `defer`/`try-catch`、不用用户 `impl` 方法、不用泛型结构体 —— 为 C 阶段「自己编译自己」铺路。
5. `SReturn` 的裸 return 用哨兵 `EStr("__return_unit__")` 表示;`SLet` 无初始化用 `EIdent("__noinit__")`。

## 与归档前端的关系

`_archive/c-backend/` 是冻结快照(不参与门禁、不再修改)。本目录的副本可以自由改:前端若与当前语法有偏差(可选分号、f-string 花括号配对等),改**副本**,并把差异记在这里。
