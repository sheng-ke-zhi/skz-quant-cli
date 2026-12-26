---
title: 读取当前题目和训练期归因
description: 胜可知开放平台有谱评测 GET /youpu/current，请求参数、返回值与调用示例。
source: https://docs.shengkezhi.com/api/youpu/current
---
# 读取当前题目和训练期归因

**`GET /youpu/current`**

无进行中的轮次时返回 `null`。默认返回题目、轮次 UUID、从 0 开始的题号和以毫秒计的服务器时间。超时题由服务器结算，题号可能推进。

追加 `?analysis=1` 读取训练期日频归因。每行依次为日期、多头收益、空头收益、基准收益和按品种估算的贡献。使用分析结果前核对 `id`、`index` 与 `strategy`，若题号已变更，请重新读取当前题。查询不暂停计时。

## 调用示例

使用已授权此接口的开放平台 Key。以下为示例数据，响应仅展示主要字段。

```bash
curl -X GET "https://api.shengkezhi.com/open/v1/youpu/current?analysis=1" \
  -H "Authorization: Bearer $SKZ_API_KEY"
```

```json
{
  "id": "8e1972ab-9c53-40ca-bc31-bceeb6634a30",
  "index": 0,
  "strategy": "DEMO_01",
  "rows": [
    [
      "2022-01-04",
      0.001,
      -0.0002,
      0.0015,
      {
        "IF999.CFX": 0.0008
      }
    ]
  ]
}
```
