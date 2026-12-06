# flowc — Aine 语言宿主实现

Aine 编译器的 Rust 宿主:词法/解析/解析确认/类型检查/解释器 + **D16 Rust 发射后端(主交付)** + 自举链(Aine 写的 transpiler,发射 C,冻结为差分参照)。

## 最新入口

```bash
cargo build --release          # 构建宿主
./target/release/aine.exe ...  # 一切命令的入口(只有这一个二进制)
```

**版本锚点**:实现进度看 `IMPLEMENTATION_LOG.md`(按时间追加,SD-N 编号 = 语义裁决轮次),语义定稿看 `../docs/audit/05-语义定稿补遗.md`,裁决索引看 `../Aine_设计决策登记簿.md`。

## 常用命令

| 命令 | 作用 | 备注 |
|---|---|---|
| `aine build-rust x.aine` | **一条龙编译**:发射 → gen.rs → rustc → exe | ✅ 主交付,产物 `x.exe` 与源码同目录 |
| `aine rust x.aine` | 只发射 Rust 源(stdout) | 差分基建用 |
| `aine run x.aine` | 解释执行 | 参照语义(M-5 ground truth) |
| `aine check x.aine` | 只做类型检查 | |
| `aine build x.aine` | Aine → C(transpiler) → zig → exe | C 后端已冻结,自举链验证用 |
| `aine ast x.aine` | 打印规范 S-表达式 AST | parse_diff 门用 |
| `aine test x.aine` | 跑 Aine 测试文件 | |
| `aine lsp` | LSP 服务(IDE 用) | |

## 验证门禁(改完代码必跑)

```bash
cargo test --release                       # 191 项(含负向集 + 发射冒烟)
python conformance/rust_diff.py            # 差分:宿主 vs D16 字节一致(当前 90 过 / 0 败)
bash conformance/parse_diff.sh             # 双解析器 AST 一致(13/13)
aine run examples/transpiler.aine          # 自举编译器自测(32 案)
```

## 目录地图

```
src/            宿主实现(lexer/parser/resolve/typeck/interp/rust_emit/lsp/veil/…)
examples/       自举链 + 差分语料 + UI 应用(见 examples/README.md 地图)
examples/_archive/  历史调试探针/陈旧变体(37 个,git 历史可查,不参与任何门禁)
conformance/    差分驱动(rust_diff.py / parse_diff.sh)+ conf_*.aine 语料
stdlib/         Aine 标准库(模块按名加载)
docs/           IDE 架构 / 语法 / 标准库 API(STD_API_SPEC.md 含内建签名表)
```

## 三层实现与差分

同一语义有三路实现,差分字节一致是本项目的核心验证武器:

1. **宿主解释器**(`src/interp.rs`)— 参照实现
2. **D16 Rust 发射**(`src/rust_emit.rs`)— 主交付,`rust_diff.py` 对宿主逐字节比对
3. **自举 C 链**(`examples/transpiler.aine` + alee/alparse/allex/…)— 冻结参照,`aine build` 走它

语义裁决流程:分歧 → `docs/audit/05-语义定稿补遗.md` 登记为 SD-N → 三路对齐 → 差分钉住。
