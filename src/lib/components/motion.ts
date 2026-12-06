import { tick } from "svelte";
import { flip } from "svelte/animate";
import { cubicOut } from "svelte/easing";
import { fly, slide } from "svelte/transition";

type MotionTiming = "feedback" | "menu" | "surface" | "page-in" | "layout" | "panel";

export function motionDuration(timing: MotionTiming) {
  const time = getComputedStyle(document.documentElement)
    .getPropertyValue(`--motion-${timing}`).trim();
  const value = Number.parseFloat(time) || 0;
  return time.endsWith("ms") ? value : value * 1000;
}

export function reveal(node: Element, { x = 0, y = 7 } = {}) {
  return fly(node, { x, y, duration: motionDuration("surface"), easing: cubicOut });
}

export function expand(node: Element) {
  return slide(node, { duration: motionDuration("layout"), easing: cubicOut });
}

export function rearrange(node: Element, positions: Parameters<typeof flip>[1]) {
  return flip(node, positions, { duration: motionDuration("layout"), easing: cubicOut });
}

let pageTransition: ViewTransition | undefined;
let pageEntrance: Animation | undefined;
let pageMotionRevision = 0;

export function finishPageMotion() {
  pageMotionRevision++;
  pageTransition?.skipTransition();
  pageEntrance?.cancel();
  pageTransition = undefined;
  pageEntrance = undefined;
}

const topLayer = "dialog:modal, .motion-popover:popover-open";

/** 只在页面状态提交时捕获内容，保留页面外的窗口控件。 */
export async function changePage(
  node: HTMLElement,
  direction: -1 | 1,
  keepOverlayLive: boolean,
  update: () => void,
) {
  finishPageMotion();
  const revision = pageMotionRevision;
  const commit = async () => {
    update();
    await tick();
  };
  // 详情退场已在揭开底页，弹窗和菜单也应保留原有层级。
  if (node.inert || node.parentElement?.querySelector(".detail-view") || document.querySelector(topLayer)) {
    return commit();
  }
  if (
    !keepOverlayLive &&
    typeof document.startViewTransition === "function" &&
    CSS.supports("selector(:active-view-transition)")
  ) {
    document.documentElement.style.setProperty(
      "--motion-page-direction", String(direction),
    );
    const transition = document.startViewTransition(commit);
    pageTransition = transition;
    void transition.ready.catch(() => {});
    const finish = () => {
      if (pageTransition === transition) pageTransition = undefined;
    };
    void transition.finished.then(finish, finish);
    return transition.updateCallbackDone;
  }

  // 文档过渡快照会盖住普通浮层。导入浮窗需要实时绘制时，仅对内容节点做入场动画。
  await commit();
  if (revision !== pageMotionRevision || document.querySelector(topLayer)) return;
  const entrance = node.animate(
    [{ opacity: 0.68 }, { opacity: 1 }],
    { duration: motionDuration("page-in"), easing: "ease-out" },
  );
  pageEntrance = entrance;
  void entrance.finished.then(() => {
    if (pageEntrance === entrance) pageEntrance = undefined;
  }, () => {});
}
