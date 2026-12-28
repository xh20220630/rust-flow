export function initialGraph() {
  return {
    nodes: [
      {
        id: "in",
        kind: "trigger" as const,
        data: { label: "收到工单" },
        detail: "收集用户反馈",
        position: { x: 0, y: 72 },
      },
      {
        id: "route",
        kind: "logic" as const,
        title: "判断优先级",
        detail: "检查问题类型和紧急程度",
        position: { x: 290, y: 72 },
      },
      {
        id: "agent",
        kind: "action" as const,
        title: "转交客服",
        detail: "加入人工处理队列",
        position: { x: 610, y: 0 },
      },
      {
        id: "auto",
        kind: "output" as const,
        title: "自动回复",
        detail: "发送常见问题解答",
        position: { x: 610, y: 144 },
      },
    ],
    edges: [
      { id: "start", source: "in", target: "route" },
      { id: "high", source: "route", target: "agent", label: "紧急" },
      { id: "normal", source: "route", target: "auto", label: "常规" },
    ],
  };
}

export const followUp = { id: "follow", title: "跟进回访", position: { x: 900, y: 0 } };
export const link = { id: "follow-link", source: "agent", target: "follow" };
