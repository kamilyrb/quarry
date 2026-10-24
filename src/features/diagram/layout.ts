// Automatic placement with ELK's layered algorithm (ADR-0020). Loaded on first use: it is large.
import type { DiagramEdge, DiagramNode } from "./graph";

export interface Point { x: number; y: number }
export interface Placed {
  nodes: (DiagramNode & Point)[];
  edges: (DiagramEdge & { points: Point[] })[];
  width: number;
  height: number;
}

type Elk = { layout(graph: unknown): Promise<ElkResult> };
interface ElkResult {
  width?: number;
  height?: number;
  children?: { id: string; x?: number; y?: number }[];
  edges?: { id: string; sections?: { startPoint: Point; endPoint: Point; bendPoints?: Point[] }[] }[];
}

let elk: Promise<Elk> | null = null;
const load = () => (elk ??= import("elkjs/lib/elk.bundled.js").then((m) => new m.default() as unknown as Elk));

export async function layout(nodes: DiagramNode[], edges: DiagramEdge[]): Promise<Placed> {
  const result = await (await load()).layout({
    id: "root",
    layoutOptions: {
      "elk.algorithm": "layered",
      "elk.direction": "RIGHT",
      "elk.edgeRouting": "ORTHOGONAL",
      "elk.layered.spacing.nodeNodeBetweenLayers": "70",
      "elk.spacing.nodeNode": "36",
      "elk.spacing.componentComponent": "60",
      "elk.layered.considerModelOrder.strategy": "NODES_AND_EDGES",
    },
    children: nodes.map((n) => ({ id: n.id, width: n.width, height: n.height })),
    edges: edges.map((e) => ({ id: e.id, sources: [e.source], targets: [e.target] })),
  });
  const pos = new Map((result.children ?? []).map((c) => [c.id, { x: c.x ?? 0, y: c.y ?? 0 }]));
  const routes = new Map((result.edges ?? []).map((e) => {
    const s = e.sections?.[0];
    return [e.id, s ? [s.startPoint, ...(s.bendPoints ?? []), s.endPoint] : []];
  }));
  return {
    nodes: nodes.map((n) => ({ ...n, ...(pos.get(n.id) ?? { x: 0, y: 0 }) })),
    edges: edges.map((e) => ({ ...e, points: routes.get(e.id) ?? [] })),
    width: result.width ?? 0,
    height: result.height ?? 0,
  };
}
