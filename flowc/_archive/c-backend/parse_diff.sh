#!/usr/bin/env bash
# P0-3 双解析器解析树差分 — conformance 常驻项。
# 同一语料分别经宿主解析器(Rust, `aine ast`)与自举解析器
# (Aine, `aine run examples/astdump.aine`)解析,规范化 S 表达式逐字节 diff。
# 判据(M-5):stdout 字节级一致(诊断文案豁免)。
# 已知表示差异(转储层归一化吸收,不算分歧):
#   - match 带绑定臂 Some(x):宿主 = 结构化 Variant,自举 = 原文文本(W50 登记,语料规避)
#   - go{} / ui{} / defer / try-catch:自举 AST 缺节点或语句/表达式位不同(W6/F 域,语料规避)
# 用法: bash conformance/parse_diff.sh
set -u
cd "$(dirname "$0")/.."
AINE=./target/release/aine.exe
pass=0; fail=0; failed=""
corpus=(
  examples/fib.aine
  examples/cons.aine
  examples/hello.aine
  examples/mapt.aine
  examples/strings.aine
  examples/closuretest.aine
  examples/vmix.aine
  examples/w34_probe.aine
  examples/w44_probe.aine
  examples/w26c_probe.aine
  examples/shadow_probe.aine
  examples/px_probe.aine
  examples/px2_probe.aine
  conformance/conf_language.aine
  conformance/conf_types.aine
  conformance/conf_values.aine
  conformance/conf_closures.aine
  conformance/conf_errors.aine
)
for f in "${corpus[@]}"; do
  [ -f "$f" ] || { echo "SKIP(缺文件) $f"; continue; }
  "$AINE" run examples/astdump.aine "$f" > /tmp/pd_boot.txt 2>/dev/null
  "$AINE" ast "$f" 2>/dev/null | head -n -1 > /tmp/pd_host.txt
  if diff -q /tmp/pd_boot.txt /tmp/pd_host.txt > /dev/null 2>&1; then
    pass=$((pass+1)); echo "OK   $f"
  else
    fail=$((fail+1)); failed="$failed $f"; echo "FAIL $f"
    diff /tmp/pd_boot.txt /tmp/pd_host.txt | head -6
  fi
done
echo "----"
echo "解析树差分: $pass 一致 / $fail 分歧$([ -n "$failed" ] && echo " (分歧:$failed)")"
[ "$fail" -eq 0 ]
