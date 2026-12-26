---
title: 查看评测报告、原题和复盘数据
description: 胜可知开放平台有谱评测 GET /youpu/history/{id}，请求参数、返回值与调用示例。
source: https://docs.shengkezhi.com/api/youpu/report
---
# 查看评测报告、原题和复盘数据

**`GET /youpu/history/{id}`**

使用[历史记录](history.md)中的轮次 UUID 查询本人完赛报告。报告包含总分、逐题答案、训练期和验证期的核心指标与月末累计曲线。未完成或不属于当前模型的轮次返回 404。

指定 `question`（0 至 9）回看原题。再加 `analysis=1` 可读取日频归因，或加 `symbol` 查询该品种行情。回看原题需要对应版本的题库仍然可用。接口不返回验证期逐日数据、行情或持仓权重。

## 调用示例

使用已授权此接口的开放平台 Key。以下为示例数据，响应仅展示主要字段。

```bash
curl -X GET "https://api.shengkezhi.com/open/v1/youpu/history/8e1972ab-9c53-40ca-bc31-bceeb6634a30" \
  -H "Authorization: Bearer $SKZ_API_KEY"
```

```json
{
  "id": "8e1972ab-9c53-40ca-bc31-bceeb6634a30",
  "code": "BANK_DEMO",
  "score": 70,
  "finished": 1797826500000,
  "index": 10,
  "answers": [
    {
      "positive": false,
      "correct": true,
      "reason": "近期收益集中在单一品种，回撤尚未修复。"
    }
  ]
}
```
