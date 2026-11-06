import { onceVisible, reducedMotion, wait } from "./motion";

const runMs = 900;
// 运行顺序：同一批并行，前一批完成才开始下一批。
const runBatches = [[1], [2, 3, 5], [4]];
const minimapScale = 200 / 1288;

type Edge = { from: HTMLElement; to: HTMLElement; path: SVGPathElement };

function nodeColor(node: HTMLElement): string {
  const color = [...node.classList].find(name => name.startsWith("nodeColor"))?.slice("nodeColor".length);
  return `var(--uiNode${color}Mid)`;
}

export function initCanvas(): void {
  const stage = document.querySelector<HTMLElement>("[data-canvas-stage]");
  const scene = stage?.querySelector<HTMLElement>("[data-canvas-scene]");
  const edgeLayer = stage?.querySelector<SVGSVGElement>("[data-canvas-edges]");
  const minimap = stage?.querySelector<HTMLElement>("[data-canvas-minimap]");
  const runButton = stage?.querySelector<HTMLButtonElement>("[data-canvas-run]");
  if (!stage || !scene || !edgeLayer || !minimap || !runButton) return;

  const nodes = [...scene.querySelectorAll<HTMLElement>(".node")];
  const nodeBySerial = new Map(nodes.map(node => [Number(node.dataset.serial), node]));
  const offsets = new Map(nodes.map(node => [node, { x: 0, y: 0 }]));
  const minimapRects = new Map(nodes.map(node => {
    const rect = document.createElement("i");
    rect.className = [...node.classList].find(name => name.startsWith("nodeColor")) ?? "";
    minimap.append(rect);
    return [node, rect];
  }));

  const edges: Edge[] = nodes.flatMap(to => (to.dataset.from?.split(",") ?? []).map(serial => {
    const from = nodeBySerial.get(Number(serial))!;
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    // 连线取源节点中间调（D6）。
    path.style.stroke = nodeColor(from);
    edgeLayer.append(path);
    return { from, to, path };
  }));

  function box(node: HTMLElement) {
    const offset = offsets.get(node)!;
    return { x: node.offsetLeft + offset.x, y: node.offsetTop + offset.y, width: node.offsetWidth, height: node.offsetHeight };
  }

  function draw(): void {
    for (const { from, to, path } of edges) {
      const source = box(from);
      const target = box(to);
      const startX = source.x + source.width;
      const startY = source.y + source.height / 2;
      const endX = target.x;
      const endY = target.y + target.height / 2;
      const bend = Math.max(40, Math.abs(endX - startX) / 2);
      path.setAttribute("d", `M ${startX} ${startY} C ${startX + bend} ${startY}, ${endX - bend} ${endY}, ${endX} ${endY}`);
    }
    for (const [node, rect] of minimapRects) {
      const { x, y, width, height } = box(node);
      rect.style.transform = `translate(${x * minimapScale}px, ${y * minimapScale}px)`;
      rect.style.width = `${width * minimapScale}px`;
      rect.style.height = `${height * minimapScale}px`;
    }
  }

  function select(target: HTMLElement | undefined): void {
    for (const node of nodes) node.classList.toggle("selected", node === target);
  }

  // 拖动只响应鼠标和触控笔：手指在画布上是滑动页面。
  for (const node of nodes) {
    node.addEventListener("pointerdown", event => {
      if (event.pointerType === "touch" || event.button !== 0) return;
      event.preventDefault();
      select(node);
      node.setPointerCapture(event.pointerId);
      node.classList.add("dragging");
      const start = { pointerX: event.clientX, pointerY: event.clientY, ...offsets.get(node)! };
      const onMove = (move: PointerEvent) => {
        const next = { x: start.x + move.clientX - start.pointerX, y: start.y + move.clientY - start.pointerY };
        offsets.set(node, next);
        node.style.transform = `translate(${next.x}px, ${next.y}px)`;
        draw();
      };
      const onUp = () => {
        node.classList.remove("dragging");
        node.removeEventListener("pointermove", onMove);
        node.removeEventListener("pointerup", onUp);
        node.removeEventListener("pointercancel", onUp);
      };
      node.addEventListener("pointermove", onMove);
      node.addEventListener("pointerup", onUp);
      node.addEventListener("pointercancel", onUp);
    });
    node.addEventListener("click", () => select(node));
  }

  for (const reference of scene.querySelectorAll<HTMLButtonElement>("[data-node-ref]")) {
    reference.addEventListener("click", () => select(nodeBySerial.get(Number(reference.dataset.nodeRef))));
  }

  // 运行一遍：节点依次出进度条，连线虚线流动（§3.2、§11.5），产物到达时淡入。
  async function run(): Promise<void> {
    if (reducedMotion()) return;
    runButton!.disabled = true;
    const never = new AbortController().signal;
    for (const node of nodes) {
      node.classList.remove("arrived");
      node.classList.add("pending");
    }
    for (const batch of runBatches) {
      const batchNodes = batch.map(serial => nodeBySerial.get(serial)!);
      for (const edge of edges) edge.path.classList.toggle("running", batchNodes.includes(edge.to));
      for (const node of batchNodes) {
        node.style.setProperty("--runDuration", `${runMs}ms`);
        node.classList.add("running");
      }
      await wait(runMs, never);
      for (const node of batchNodes) {
        node.classList.remove("running", "pending");
        node.classList.add("arrived");
      }
    }
    for (const edge of edges) edge.path.classList.remove("running");
    runButton!.disabled = false;
  }

  runButton.addEventListener("click", () => void run());
  draw();
  new ResizeObserver(draw).observe(scene);
  onceVisible(stage, () => void run(), 0.4);
}
