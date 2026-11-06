import { reducedMotion, token, tokenMs, wait } from "./motion";
import { scenarios, type MemberStep, type PermissionStep, type SimpleStep, type Step, type TextStep, type ToolStep } from "./scenarios";

const typingMs = 34;
const streamMs = 22;
const toolMs = 780;
const pauseMs = 420;
const tourPauseMs = 5200;

function iconElement(id: string): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", `#${id}`);
  svg.append(use);
  return svg;
}

function element<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

export function initChat(): void {
  const stage = document.querySelector<HTMLElement>("[data-coda-stage]");
  const track = stage?.querySelector<HTMLElement>("[data-chat-track]");
  const progress = stage?.querySelector<HTMLElement>("[data-chat-progress]");
  const input = stage?.querySelector<HTMLElement>("[data-chat-input]");
  const send = stage?.querySelector<HTMLElement>("[data-chat-send]");
  const cardBar = stage?.querySelector<HTMLElement>("[data-card-bar]");
  if (!stage || !track || !progress || !input || !send || !cardBar) return;

  const controls = [...stage.querySelectorAll<HTMLButtonElement>("[data-scenario]")];
  let playing = new AbortController();
  let touched = false;

  function setProgress(text: string): void {
    progress!.replaceChildren(...(text ? [element("span", "", text)] : []));
  }

  function resetInput(): void {
    input!.replaceChildren(element("span", "placeholder", "和 Coda 说点什么"));
  }

  // 替主人在输入条里打字，再按下发送；气泡由 owner 步骤弹出。
  async function typeOwner(text: string, signal: AbortSignal): Promise<boolean> {
    if (reducedMotion()) return true;
    const typed = document.createElement("span");
    input!.replaceChildren(typed, element("span", "caret"));
    for (let length = 1; length <= text.length; length += 1) {
      typed.textContent = text.slice(0, length);
      if (!(await wait(typingMs, signal))) return false;
    }
    if (!(await wait(pauseMs, signal))) return false;
    send!.classList.add("pressed");
    if (!(await wait(tokenMs("--uiDurationFast"), signal))) return false;
    send!.classList.remove("pressed");
    resetInput();
    return true;
  }

  async function stream(target: HTMLElement, text: string, signal: AbortSignal): Promise<boolean> {
    if (reducedMotion()) {
      target.textContent = text;
      return true;
    }
    for (let length = 2; length < text.length + 2; length += 2) {
      target.textContent = text.slice(0, length);
      if (!(await wait(streamMs, signal))) return false;
    }
    return true;
  }

  async function playTool(step: ToolStep, signal: AbortSignal): Promise<boolean> {
    setProgress(step.running);
    const line = element("span", "toolLine");
    line.append(iconElement(step.icon), step.running);
    if (step.detail) line.append(element("small", "", step.detail));
    track!.append(line);
    if (!(await wait(toolMs, signal))) return false;
    line.childNodes[1]!.textContent = step.done;
    setProgress("");
    return wait(pauseMs / 2, signal);
  }

  async function playMember(step: MemberStep, signal: AbortSignal): Promise<boolean> {
    setProgress(`正在等 ${step.name} 回复`);
    if (!(await wait(toolMs, signal))) return false;
    setProgress("");
    const message = element("div", "message member");
    const avatar = element("img", "");
    avatar.src = stage!.querySelector<HTMLImageElement>(`[data-member="${step.name}"]`)?.src ?? "";
    avatar.alt = "";
    avatar.width = 28;
    avatar.height = 28;
    const body = element("div", "memberBody");
    const text = element("div", "memberText");
    body.append(element("span", "memberName", step.name), text);
    message.append(avatar, body);
    track!.append(message);
    return stream(text, step.text, signal);
  }

  async function playText(step: TextStep, signal: AbortSignal): Promise<boolean> {
    if (step.kind === "time") {
      if (!(await wait(pauseMs * 2, signal))) return false;
      track!.append(element("span", "timeMark", step.text));
      return wait(pauseMs, signal);
    }
    if (step.kind === "owner") {
      if (!(await typeOwner(step.text, signal))) return false;
      track!.append(element("div", "message owner", step.text));
      return wait(pauseMs, signal);
    }
    const bubble = element("div", "message reply");
    track!.append(bubble);
    return stream(bubble, step.text, signal);
  }

  function playSimple(step: SimpleStep, signal: AbortSignal): Promise<boolean> {
    if (step.kind === "tool") return playTool(step, signal);
    if (step.kind === "member") return playMember(step, signal);
    return playText(step, signal);
  }

  // 授权卡不会替主人点：一直等到点了按钮，或切到别的场景。
  async function playPermission(step: PermissionStep, signal: AbortSignal): Promise<boolean> {
    setProgress("等你授权");
    const card = element("div", "permissionCard");
    const head = element("div", "permissionHead");
    head.append(iconElement("iconShieldCheck"), element("span", "", step.question));
    const actions = element("div", "permissionActions");
    const choices = [
      { label: "允许", className: "button primary", state: "已允许，正在执行…", next: step.allowed },
      { label: "本轮都允许", className: "button secondary", state: "本轮都允许，正在执行…", next: step.allowed },
      { label: "拒绝", className: "button secondary", state: "未授权", next: step.denied },
    ];
    card.append(head, element("pre", "", step.command), actions);
    const picked = new Promise<(typeof choices)[number] | undefined>(resolve => {
      signal.addEventListener("abort", () => resolve(undefined), { once: true });
      for (const choice of choices) {
        const button = element("button", choice.className, choice.label);
        button.type = "button";
        button.addEventListener("click", () => {
          touched = true;
          resolve(choice);
        });
        actions.append(button);
      }
    });
    track!.append(card);
    const choice = await picked;
    if (!choice) return false;
    setProgress("");
    const state = element("span", "permissionState", choice.state);
    actions.replaceWith(state);
    for (const next of choice.next) {
      if (!(await playSimple(next, signal))) return false;
    }
    if (choice.next === step.allowed) state.textContent = choice.label === "允许" ? "已允许" : "本轮都允许";
    return true;
  }

  async function play(steps: Step[], signal: AbortSignal): Promise<boolean> {
    track!.replaceChildren();
    setProgress("");
    resetInput();
    for (const step of steps) {
      const finished = step.kind === "permission" ? await playPermission(step, signal) : await playSimple(step, signal);
      if (!finished) return false;
    }
    return true;
  }

  function markActive(index: number): void {
    for (const control of controls) {
      const active = Number(control.dataset.scenario) === index;
      control.classList.toggle("active", active);
      control.setAttribute("aria-pressed", String(active));
    }
    // 窄屏卡牌栏横向滚动：只滚牌栏自己，不带动页面。
    const card = cardBar!.querySelector<HTMLElement>(`[data-scenario="${index}"]`);
    if (card && cardBar!.scrollWidth > cardBar!.clientWidth) {
      cardBar!.scrollTo({ left: card.offsetLeft - (cardBar!.clientWidth - card.offsetWidth) / 2, behavior: reducedMotion() ? "auto" : "smooth" });
    }
  }

  const chatColumn = track.closest(".chatColumn")!;
  let inView = false;
  let onInView: (() => void) | undefined;
  new IntersectionObserver(([entry]) => {
    inView = entry!.isIntersecting;
    if (inView) onInView?.();
  }, { threshold: 0.6 }).observe(chatColumn);

  function untilInView(signal: AbortSignal): Promise<void> {
    if (inView) return Promise.resolve();
    return new Promise(resolve => {
      const done = () => {
        onInView = undefined;
        resolve();
      };
      onInView = done;
      signal.addEventListener("abort", done, { once: true });
    });
  }

  // 没人操作时依次播完所有场景，停在需要主人回答的授权卡上；一旦点过就不再自动切换。滚出视口时等它回来，不在看不见的地方往下播。
  async function tour(): Promise<void> {
    const controller = playing;
    for (let index = 0; index < scenarios.length; index += 1) {
      markActive(index);
      await untilInView(controller.signal);
      if (controller.signal.aborted) return;
      const finished = await play(scenarios[index]!, controller.signal);
      if (!finished || touched || index === scenarios.length - 1) return;
      if (reducedMotion() || !(await wait(tourPauseMs, controller.signal))) return;
    }
  }

  for (const control of controls) {
    control.addEventListener("click", () => {
      touched = true;
      playing.abort();
      playing = new AbortController();
      const index = Number(control.dataset.scenario);
      markActive(index);
      void play(scenarios[index]!, playing.signal);
    });
  }

  // 内容变高时贴底，再让整块消息从原位置平滑顶上去（§11.6）；composite: add 让连续增长的位移叠加，不跳。
  let trackHeight = 0;
  new ResizeObserver(([entry]) => {
    const height = entry!.contentRect.height;
    const delta = height - trackHeight;
    trackHeight = height;
    if (delta <= 0 || reducedMotion()) return;
    track.animate(
      [{ transform: `translateY(${delta}px)` }, { transform: "none" }],
      { duration: tokenMs("--uiDurationSlow"), easing: token("--uiEaseOutExpo"), composite: "add" },
    );
  }).observe(track);

  void tour();
}
