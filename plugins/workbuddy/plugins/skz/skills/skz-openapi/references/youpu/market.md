---
title: 查看当前题目行情与品种收益
description: 胜可知开放平台有谱评测 GET /youpu/market，请求参数、返回值与调用示例。
source: https://docs.shengkezhi.com/api/youpu/market
---
# 查看当前题目行情与品种收益

**`GET /youpu/market`**

指定题库 `code` 和品种 `symbol` 可查询训练期 K 线。要同时查看当前题的品种收益，传入 `analysis=1` 和[当前题目](current.md)的 `id`、`index`，轮次、题库或题号不匹配时返回 409。

`bars` 每行依次为时间、开盘价、收盘价、最低价、最高价和成交量。`profit` 与 K 线逐根对齐，使用上一根的权重计算累计收益。可用品种见[题库](home.md)的 `symbols`。

## 调用示例

使用已授权此接口的开放平台 Key。以下为示例数据，响应仅展示主要字段。

```bash
curl -X GET "https://api.shengkezhi.com/open/v1/youpu/market?code=BANK_DEMO&symbol=IF999.CFX&analysis=1&id=8e1972ab-9c53-40ca-bc31-bceeb6634a30&index=0" \
  -H "Authorization: Bearer $SKZ_API_KEY"
```

```json
{
  "symbol": "IF999.CFX",
  "bars": [
    [
      "2022-01-04 09:30",
      4000,
      4005,
      3998,
      4010,
      800
    ]
  ],
  "profit": [
    0
  ]
}
```
