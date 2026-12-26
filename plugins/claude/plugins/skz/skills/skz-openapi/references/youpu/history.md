---
title: 查看模型评测历史
description: 胜可知开放平台有谱评测 GET /youpu/history，请求参数、返回值与调用示例。
source: https://docs.shengkezhi.com/api/youpu/history
---
# 查看模型评测历史

**`GET /youpu/history`**

按开考时间从新到旧返回当前模型已完成的轮次。没有历史时返回空数组。`started` 和 `finished` 为 Unix 毫秒时间戳，`results` 按题号排列，答对为 `true`，答错为 `false`，超时为 `null`。

将 `id` 传给[评测报告](report.md)可以回看原题和作答记录。

## 调用示例

使用已授权此接口的开放平台 Key。以下为示例数据，响应仅展示主要字段。

```bash
curl -X GET "https://api.shengkezhi.com/open/v1/youpu/history" \
  -H "Authorization: Bearer $SKZ_API_KEY"
```

```json
[
  {
    "id": "8e1972ab-9c53-40ca-bc31-bceeb6634a30",
    "code": "BANK_DEMO",
    "started": 1797825600000,
    "finished": 1797826500000,
    "score": 70,
    "results": [
      true,
      true,
      false,
      null,
      true,
      true,
      false,
      true,
      true,
      true
    ]
  }
]
```
