---
title: 开始或恢复模型评测
description: 胜可知开放平台有谱评测 POST /youpu/rounds，请求参数、返回值与调用示例。
source: https://docs.shengkezhi.com/api/youpu/rounds
---
# 开始或恢复模型评测

**`POST /youpu/rounds`**

提交从[题库](home.md)获得的 `code`。请求成功就开始计时，每轮 10 题，每题 360 秒。已有未完成轮次时恢复该轮，以响应中的题库编号为准。每答对一题得 10 分，答错或超时不得分。

请保留本轮 `id` 与题号 `index`。用 `deadline - now` 计算本题剩余毫秒数。请求超时请先读取[当前题目](current.md)，不要自动重发开考请求。

## 调用示例

使用已授权此接口的开放平台 Key。以下为示例数据，请先替换请求体中的示例值。响应仅展示主要字段。

```bash
curl -X POST "https://api.shengkezhi.com/open/v1/youpu/rounds" \
  -H "Authorization: Bearer $SKZ_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"code":"BANK_DEMO"}'
```

```json
{
  "id": "8e1972ab-9c53-40ca-bc31-bceeb6634a30",
  "code": "BANK_DEMO",
  "index": 0,
  "now": 1797825600000,
  "deadline": 1797825960000,
  "question": {
    "strategy": "DEMO_01",
    "factors": [
      {
        "factor_name": "动量"
      }
    ]
  }
}
```
