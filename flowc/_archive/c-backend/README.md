# C 后端(自举链)— 已冻结归档,勿动

**状态:冻结。** 本目录是 Aine 自举 C 链的完整快照,自 2026-12-06 起不再参与任何门禁、不再维护、不再优化。

## 为什么冻结
C 后端不再是交付身份 —— **D16(Rust 发射)是唯一交付后端**。C 链此前的作用是"自举链健康证明 + 差分参照",但它带来的是持续的维护成本(发射器 bug 族、值语义 O(n²) 拷贝导致的量级问题),而 D16 已经把同一批语义覆盖到逐字节一致。

最后一次实测(2026-12-06):C 链自编译 transpiler.aine 需 **2.1 亿次分配**、峰值 21 GB,最终 OOM;这不是缺陷,是冻结前就已存在的价值语义拷贝模型,按冻结定位归档而非修复。

## 内容
| 文件 | 作用 |
|---|---|
| `transpiler.aine` | 自举编译器驱动(C 发射) |
| `alee.aine` | C 发射器主体 |
| `alparse / allex / alstr / alcollect / altype / altypeck / alvalueal / alrender` | 自举前端与分析链 |
| `alinterp.aine` | Aine 写的解释器(独立实现,曾作差分语料) |
| `astdump.aine` | Aine 写的 AST 转储(曾作 parse_diff 门禁的另一侧) |
| `ide.aine` | 依赖 C 专用 `rt_*` 自绘轨的 IDE 应用 |
| `parser_stmt / parser_expr / hostparsetest / modtest_util` | 自举链/自测的伴生语料 |
| `parse_diff.sh` | 双解析器 AST 差分脚本(依赖 `astdump.aine`) |

## 连带退役的门禁
- `aine run examples/transpiler.aine`(32 案自举自测)
- `bash conformance/parse_diff.sh`(宿主解析器 vs 自举解析器,13/13)
- 差分语料中的 `transpiler / alinterp / parser_expr`(PASS)与 `al* / astdump / ide / parser_stmt`(HOST_SKIP)

现役门禁只剩:`cargo test --release`、`python conformance/rust_diff.py`。

## 恢复方法
1. `git log -- _archive/c-backend/` 查历史,或直接解压同目录的 `c-backend.zip`;
2. 把需要的 `.aine` 放回 `flowc/examples/`,`parse_diff.sh` 放回 `flowc/conformance/`;
3. `aine build` 会自动重新可用(`main.rs` 从 `examples/transpiler.aine` 取驱动)。

**注意**:恢复前先确认 D16 是否已经覆盖你要验证的语义 —— 只有 D16 无法表达的东西才值得把 C 链捞回来。
