"""自举 Rust 后端(M6)的差分门禁。

对白名单里的每个语料:
  1. 宿主解释器跑一遍 → 参照 stdout
  2. Aine 写的发射器(flowc/selfhost/arust.aine)产出 .rs
  3. rustc 编译 → 运行 → stdout
  4. 逐字节比对(行为等价口径; 不要求与 D16 的 .rs 一致)

用法: python conformance/selfhost_diff.py
"""
import os, subprocess, sys

NL = chr(10)
DIR = 'examples'
BUILD = 'build/_sh'
SELFHOST = 'selfhost/arust.aine'
os.makedirs(BUILD, exist_ok=True)

AINE = './target/release/aine.exe'

# 里程碑 A1 白名单; A2 扩到基础子集(见 docs/audit/05-语义定稿补遗.md SD-23)
WHITELIST = [
    'hello.aine',
    'fib.aine',
    'strings.aine',
    'mapt.aine',
    'looptest.aine',
    'looptest2.aine',
    'records.aine',
]


def run(cmd, timeout=300):
    env = dict(os.environ)
    env['AINE_UI_HEADLESS'] = '1'
    try:
        p = subprocess.run(cmd, capture_output=True, timeout=timeout, shell=False, env=env)
        return p.returncode, p.stdout, p.stderr
    except subprocess.TimeoutExpired:
        return 124, b'', b'TIMEOUT'


def main():
    results = []
    for name in WHITELIST:
        path = os.path.join(DIR, name)
        if not os.path.exists(path):
            results.append((name, 'MISSING', ''))
            continue
        rc_h, out_h, err_h = run([AINE, 'run', path])
        if rc_h != 0:
            results.append((name, 'HOST_FAIL', err_h.decode('utf-8', 'replace')[:100]))
            continue
        gen = os.path.join(BUILD, name[:-5] + '_sh.rs')
        rc_e, _, err_e = run([AINE, 'run', SELFHOST, path, gen])
        if rc_e != 0 or not os.path.exists(gen):
            msg = err_e.decode('utf-8', 'replace').split(NL)
            results.append((name, 'EMIT_FAIL', NL.join(msg[:2])))
            continue
        exe = os.path.join(BUILD, name[:-5] + '_sh.exe')
        rc_c, _, err_c = run(['rustc', '--edition', '2021', '-C', 'link-args=/STACK:16777216', '-o', exe, gen], timeout=180)
        if rc_c != 0:
            msg = err_c.decode('utf-8', 'replace').split(NL)
            results.append((name, 'RUSTC_FAIL', NL.join(msg[:2])))
            continue
        rc_r, out_r, _ = run([exe])
        if rc_r != 0:
            results.append((name, 'RUN_FAIL', ''))
            continue
        if out_h == out_r:
            results.append((name, 'PASS', ''))
        else:
            results.append((name, 'DIFF_FAIL', ''))

    print('== 自举 Rust 后端差分(M6-A) ==')
    np = sum(1 for r in results if r[1] == 'PASS')
    print('PASS: %d / %d' % (np, len(results)))
    for n, s, m in results:
        if s != 'PASS':
            print('%-20s %s %s' % (n, s, m.replace(NL, ' | ')[:110]))
    print('PASS list:', ', '.join(n for n, s, _ in results if s == 'PASS'))
    return 0 if np == len(results) else 1


if __name__ == '__main__':
    sys.exit(main())
