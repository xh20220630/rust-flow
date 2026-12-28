import { convertToExcalidrawElements as convert } from "@excalidraw/excalidraw";

const ink = "#27324a",
  purple = "#6741d9",
  green = "#087f5b";
const label = (x, y, text, fontSize = 20, strokeColor = ink, extra = {}) => ({
  type: "text",
  x,
  y,
  text,
  fontSize,
  strokeColor,
  fontFamily: 5,
  ...extra,
});
const stroke = (x, y, points, strokeColor = ink, extra = {}) => ({
  type: "line",
  x,
  y,
  points,
  strokeColor,
  strokeWidth: 2,
  ...extra,
});
const shape = (id, type, x, y, width, height, backgroundColor, strokeColor, text) => ({
  id,
  type,
  x,
  y,
  width,
  height,
  backgroundColor,
  strokeColor,
  fillStyle: "solid",
  roundness: { type: 2 },
  label: { text, fontSize: 22, strokeColor: ink, fontFamily: 5 },
});
const arrow = (x, y, points, start, end, extra = {}) => ({
  type: "arrow",
  x,
  y,
  points,
  start: { id: start },
  end: { id: end },
  endArrowhead: "arrow",
  strokeColor: ink,
  ...extra,
});

function seeded(list) {
  const scene = convert(
    list.map((e, i) => ({ id: "item-" + i, seed: 1337 + i * 101, roughness: 1, ...e })),
    { regenerateIds: false },
  );
  return scene.map((e, i) => ({ ...e, seed: 7919 * (i + 1) }));
}

export function example() {
  return seeded([
    stroke(
      332,
      92,
      [
        [0, 0],
        [89, -3],
        [162, 1],
        [294, -4],
      ],
      "#d0bfff",
      { strokeWidth: 9, roughness: 1.5 },
    ),
    label(322, 38, "从灵感到产品上线", 38),
    label(662, 55, "ship it!", 27, purple, { angle: -0.12 }),
    stroke(
      655,
      74,
      [
        [0, 0],
        [-13, -1],
        [-7, -8],
      ],
      purple,
    ),
    {
      type: "ellipse",
      x: 244,
      y: 37,
      width: 46,
      height: 48,
      backgroundColor: "#ffec99",
      fillStyle: "solid",
      strokeColor: "#e67700",
    },
    stroke(
      255,
      79,
      [
        [0, 0],
        [4, 13],
        [20, 12],
        [25, 0],
      ],
      "#e67700",
    ),
    stroke(
      261,
      99,
      [
        [0, 0],
        [12, -1],
      ],
      "#e67700",
    ),
    ...[
      [231, 40, 7, 5],
      [243, 19, 4, 8],
      [268, 13, 0, 10],
      [292, 20, -5, 9],
      [304, 42, -7, 4],
    ].map(([x, y, dx, dy]) =>
      stroke(
        x,
        y,
        [
          [0, 0],
          [dx, dy],
        ],
        "#f59f00",
      ),
    ),
    shape("idea", "ellipse", 6, 206, 167, 100, "#ffec99", "#e67700", "收集灵感"),
    shape("draft", "rectangle", 265, 205, 174, 102, "#d0bfff", purple, "绘制原型"),
    shape("check", "diamond", 526, 168, 211, 177, "#a5d8ff", "#1971c2", "可行吗？"),
    shape("ship", "rectangle", 840, 205, 173, 102, "#96f2d7", green, "发布上线"),
    arrow(
      180,
      256,
      [
        [0, 0],
        [78, 0],
      ],
      "idea",
      "draft",
    ),
    arrow(
      446,
      256,
      [
        [0, 0],
        [73, 0],
      ],
      "draft",
      "check",
    ),
    arrow(
      744,
      256,
      [
        [0, 0],
        [89, 0],
      ],
      "check",
      "ship",
    ),
    label(773, 216, "是", 18, green),
    arrow(
      632,
      352,
      [
        [0, 0],
        [0, 90],
        [-280, 90],
        [-280, -38],
      ],
      "check",
      "draft",
      { strokeColor: purple, roundness: { type: 2 }, strokeStyle: "dashed" },
    ),
    label(648, 367, "否", 18, purple),
    label(424, 401, "收集反馈，继续迭代", 18, purple),
    stroke(
      908,
      154,
      [
        [0, 0],
        [81, -35],
        [59, 30],
        [39, 11],
        [23, 23],
        [22, 6],
        [0, 0],
      ],
      green,
      { fillStyle: "hachure", backgroundColor: "#96f2d7" },
    ),
    stroke(
      930,
      160,
      [
        [0, 0],
        [59, -41],
        [17, 5],
      ],
      green,
    ),
    stroke(
      833,
      153,
      [
        [0, 0],
        [24, 13],
        [40, 9],
        [38, -6],
        [26, -6],
        [27, 7],
        [53, 16],
        [79, 13],
      ],
      green,
      { roundness: { type: 2 }, strokeStyle: "dashed", strokeWidth: 1 },
    ),
    label(1, 359, "Quick notes", 24, "#d97706", { angle: -0.08 }),
    stroke(
      0,
      398,
      [
        [0, 0],
        [142, -9],
      ],
      "#ffc078",
      { strokeWidth: 3 },
    ),
    label(6, 415, "✦  访谈 3 位用户", 18, "#6b5c43"),
    label(6, 450, "✦  画一张草图", 18, "#6b5c43"),
    stroke(
      835,
      384,
      [
        [0, 0],
        [10, 12],
        [30, -12],
      ],
      green,
      { strokeWidth: 3 },
    ),
    label(878, 367, "Done!", 28, green, { angle: -0.08 }),
    stroke(
      876,
      410,
      [
        [0, 0],
        [86, -7],
      ],
      "#63e6be",
      { strokeWidth: 4 },
    ),
  ]);
}

export function workload(count = 1200) {
  const colors = ["#b2f2bb", "#d0bfff", "#ffec99", "#a5d8ff", "#ffc9c9"];
  return seeded(
    Array.from({ length: count }, (_, i) => {
      const x = (i % 40) * 30 + 40,
        y = Math.floor(i / 40) * 20 + 32;
      const base = {
        x,
        y,
        width: 21,
        height: 14,
        strokeWidth: 1,
        strokeColor: ink,
        backgroundColor: colors[i % 5],
        fillStyle: i % 4 === 0 ? "hachure" : "solid",
      };
      switch (i % 10) {
        case 0:
          return label(x, y, "A" + i, 10, ink, { fontFamily: 2 });
        case 1:
          return {
            ...base,
            type: "arrow",
            points: [
              [0, 12],
              [20, 1],
            ],
            endArrowhead: "arrow",
            backgroundColor: "transparent",
          };
        case 2:
          return {
            ...base,
            type: "freedraw",
            points: [
              [0, 9],
              [6, 2],
              [14, 12],
              [21, 4],
            ],
            pressures: [],
            simulatePressure: true,
            backgroundColor: "transparent",
          };
        default:
          return { ...base, type: ["rectangle", "diamond", "ellipse"][i % 3] };
      }
    }),
  );
}

// 所有节点都有独立的文档 ID。重复样式让两种渲染器收到相同的视觉输入。
export async function manyNodes(count, progress) {
  const colors = [
    ["#6741d9", "#e5dbff"],
    ["#1971c2", "#d0ebff"],
    ["#099268", "#c3fae8"],
    ["#f08c00", "#ffec99"],
    ["#e8590c", "#ffe8cc"],
    ["#c2255c", "#ffdeeb"],
  ];
  const templates = seeded(
    colors.flatMap(([strokeColor, backgroundColor]) =>
      ["rectangle", "ellipse", "diamond"].map((type) => ({
        type,
        x: 0,
        y: 0,
        width: 22,
        height: 13,
        strokeWidth: 1,
        strokeColor,
        backgroundColor,
        fillStyle: "solid",
        roughness: 0,
        roundness: type === "rectangle" ? { type: 3, value: 3 } : null,
      })),
    ),
  );
  const elements = new Array(count);
  const columns = Math.ceil(Math.sqrt(count));
  const rows = Math.ceil(count / columns);
  for (let i = 0; i < count; i++) {
    const col = i % columns,
      row = Math.floor(i / columns);
    const color = (Math.floor(row / 5) + Math.floor(col / 6) * 5) % colors.length;
    const template = templates[color * 3 + ((row + col) % 3)];
    elements[i] = {
      ...template,
      id: "node-" + i,
      x: col * 30,
      y: row * 18,
      index: null,
      groupIds: [],
      boundElements: null,
      versionNonce: i + 1,
    };
    if (i % 8192 === 8191) {
      progress(i + 1);
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
  }
  return { elements, width: columns * 30, height: rows * 18, columns };
}
