# examples/ 语料地图

顶层 99 个 `.aine` 全部是**活文件**(参与编译验证或自举链);历史调试探针在 `_archive/`(37 个,不参与任何门禁)。

## 调用速查

```bash
# 编译一条龙(SD-17 后主入口)
../target/release/aine.exe build-rust pkg_tool.aine   # → pkg_tool.exe

# 差分全套(77 语料宿主 vs D16 字节一致)
python conformance/rust_diff.py
```

## 分类

### 自举 C 链 —— 已冻结归档(2026-12-06)
`transpiler / alee / alparse / allex / alstr / alcollect / altype / altypeck / alvalueal / alrender / alinterp / astdump / ide / parser_stmt / parser_expr / hostparsetest / modtest_util` 全部移到 `../_archive/c-backend/`(含 `c-backend.zip` 与说明),**不再参与任何门禁**。D16 是唯一交付后端;C 链只在 D16 无法表达某语义时才考虑捞回。

### 差分语料(80 个,rust_diff.py 自动枚举顶层)
fib / hello / cons / mapt / jsontest / strings / records / closuretest / hotest / mini2·3·24·25·26·30·31 / _wv 系列 / esctest 系列 / probe_* 系列 / dynmap / globmw / fileops …(全量清单以 `rust_diff.py` 输出的 PASS list 为准)

### 自举工具链应用(SD-18 复活)
`pkg_tool`(包管理:编译 examples/myapp)/ `fmt_tool`(格式化)/ `compiler_service`(Tooling Protocol 服务)

### UI 应用(交互类,差分 SKIP)
`account_book`(SD-16b 项级组件验收)/ `uiwidgets`(SD-16 语句级)/ `counter` / `snake` / `paint` / `notepad` / `calc` / `chat` / `ui_demo` / `clock` / `weather` / `todo_app`

### 特殊语义钉子
`netgo`(build-rust + http + go 线程,网络差分 SKIP)/ `bigstr`(性能)/ `zhstringtest`(CJK)/ `dynmap`(SD-19 动态容器链)/ `globmw`(SD-19 @global 读改写)/ `fileops`(SD-19 文件/进程内建,固定沙箱 `_fileops_tmp` 幂等)/ `w48_min / w51_probe / px_probe`(历史语义回归钉子,保留勿动)

### 负运行时语料(宿主故意 Err 退出,rc=1 属预期)
`todo`(Err 传播演示)

### _archive/(37 个,勿删——历史可查)
W48 前的词法/解析调试器(isdbg*/tok*/parsetest*)、陈旧变体(esctest2/5/7、mini1/4/6/7/8)、一次性探针(probe_*/tpdrv/_vb/_wv5)等。这些文件**冻结在旧形状**(内联类型块缺 `line`、SReturn 旧载荷),复活方法见 `docs/audit/05-语义定稿补遗.md` SD-18。

## 规则

- 新语料放顶层才会进差分枚举;网络/时钟/交互类加进 `conformance/rust_diff.py` 的 SKIP 集
- 模块文件改名 = 断自举链(al* 十件);移动前先 `grep -l "^module <名>" examples/*.aine`
- 历史探针直接进 `_archive/`,不留在顶层
