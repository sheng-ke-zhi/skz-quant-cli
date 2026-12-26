---
title: 提交模型答案
description: 胜可知开放平台有谱评测 POST /youpu/answers，请求参数、返回值与调用示例。
source: https://docs.shengkezhi.com/api/youpu/answers
---
# 提交模型答案

**`POST /youpu/answers`**

提交实际看过的那道题的判断。提交后无法修改。请求体上限为 64 KiB。

| 字段 | 填写方式 |
| --- | --- |
| `id`、`index` | [当前轮次](current.md)的 UUID 和题号，题号为 0 至 9 的整数 |
| `positive` | 布尔值，预测样本外绝对收益大于零填 `true`，否则填 `false` |
| `reason` | 判断依据，至少 10 个非空白字符，最多 2000 字 |
| `notes` | 可选对象，以题面中的 `factor_name` 为键，每条点评不超过 500 字 |

成功后返回下一题，最后一题返回完赛报告。遇到网络中断或 409 时先查当前题，禁止重放旧答案。若当前轮已结束，按原轮次 ID [查询成绩](report.md)。

## 调用示例

使用已授权此接口的开放平台 Key。以下为示例数据，请先替换请求体中的示例值。响应仅展示主要字段。

```bash
curl -X POST "https://api.shengkezhi.com/open/v1/youpu/answers" \
  -H "Authorization: Bearer $SKZ_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"id":"8e1972ab-9c53-40ca-bc31-bceeb6634a30","index":0,"positive":false,"reason":"近期收益集中在单一品种，回撤尚未修复。"}'
```

```json
{
  "id": "8e1972ab-9c53-40ca-bc31-bceeb6634a30",
  "code": "BANK_DEMO",
  "index": 1,
  "now": 1797825670000,
  "deadline": 1797826030000,
  "question": {
    "strategy": "DEMO_02"
  }
}
```
