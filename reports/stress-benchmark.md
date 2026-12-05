# 规模压测报告（任务 43）

## 定性

压力集只测**鲁棒性与规模**，不参与通过判定，也不能用来声称任何准确率。
所有行来自同一份脱敏样例件的复制，指标名一致，天然不适合做归并准确率评估。

## 四个可核对的数

| 指标 | 实测值 | 门槛 | 判定 |
|------|--------|------|------|
| 报送件份数 | 110 份 | 10–30 份（生成器可到 110） | 达标 |
| 指标记录数 | 550 行 | ≥ 300 行 | 达标 |
| 端到端耗时 | 6.68 s（测试内复跑 7.66 s） | ≤ 30 s（spec.md §1） | 达标 |
| 峰值常驻内存（RSS） | 30,818,304 B ≈ 29.4 MiB | 无硬门槛，记录备查 | 记录 |

## 测试环境与方法

- 机器：macOS，Rust 1.98.0，dev profile 二进制（`target/debug/medcom-report`）。
- 输入：`tests/stress/inbox/2026-01/STRESS_*`，由
  `python3 tools/gen_stress.py --out tests/stress --copies 110` 生成。
- 目录：`inbox/<period>/<member_code>/`，110 个成员单位各 1 份 PDF。
- 指标目录：`catalog/catalog.csv`（24 条白名单）。
- 命令：

  ```bash
  /usr/bin/time -l ./target/debug/medcom-report extract-batch \
    tests/stress/inbox/2026-01 --period 2026-01 \
    --catalog catalog/catalog.csv --out /tmp/medcom-stress-out
  ```

- 耗时三次采样：6.76 s、6.68 s、7.66 s（测试内），均低于 30 s 基线。
- 内存取自 `/usr/bin/time -l` 的 `maximum resident set size`。

## 输出核对

```text
OK   抽取完成：110 份件 · 550 行指标 · 220 页需重处理 · 0 份件失败
     summary.csv 550 行 · provenance.csv 550 行 · needs_reprocess.csv 220 行 · manifest.json 110 份件
     幂等键：4205b3ac68440ba3a638c03a8b2b7a617a9a1d0cc3bba2717e4b9beaf88bb380
```

- 溯源完整率 100%：summary 550 行 ↔ provenance 550 行，逐行 record_id 唯一。
- 220 页需重处理来自样例件自带的坏编码页与竖排注，按固定原因枚举进清单，不静默填 0。
- 单件零失败：110 份全部解析成功，无 `parse_error`。

## 脏数据鲁棒性

生成器另造三类脏输入，验证不崩、不静默吞错：

| 脏数据 | 落点 | 预期 |
|--------|------|------|
| GBK 文件名清单 | `tests/stress/报送清单_GBK.txt` | 文件名只作线索，不作成员编码权威源 |
| 生僻字（四字节）指标名 | `tests/stress/catalog_dirty.csv` 的 `M005` | UTF-8 落盘不乱码 |
| 超长字段（300 字符） | `tests/stress/catalog_dirty.csv` 的 `M004` | 不截断、不崩 |
| 缺列（无 template_version） | `tests/stress/catalog_dirty.csv` 的 `M006` | 加载校验能报出，不静默补空 |

> 压测数字只说明「跑得完、跑得快、不静默错」，不说明「抽得准」。
> 准确率只看 `reports/gold-matrix-l1.md` / `l2.md` / `l3.md` 三份金标准矩阵。
