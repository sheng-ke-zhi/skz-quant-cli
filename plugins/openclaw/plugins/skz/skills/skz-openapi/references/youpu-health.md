---
title: 有谱服务状态
description: 检查评测服务是否就绪，无需凭据。
source: https://api.shengkezhi.com/open/v1/youpu/health
---
# 有谱服务状态

**`GET /youpu/health`**

使用 `skz youpu health` 通过网关匿名查询，不发送凭据。响应的 `status`、`evaluation_ready` 和 `cli_sso` 表示服务状态、评测就绪状态和登录能力。此请求不检查个人权限，不会开考。
